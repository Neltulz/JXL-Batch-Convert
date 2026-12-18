//! Guarded output timestamp copying through the project-owned Windows helper.
//! This does not authorize publication or any action on the source.
use crate::{
    process_runner::{run_tool, ToolError},
    source_identity::{same_verified_output, SourceIdentity, SourceSnapshot},
};
use std::{
    ffi::OsString,
    io,
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(crate) struct TimestampPolicy<'a> {
    pub helper: &'a Path,
    pub creation: bool,
    pub modified: bool,
    pub timeout: Duration,
}

pub fn copy_times(
    source: &SourceSnapshot,
    output: &Path,
    expected: &SourceIdentity,
    helper: &Path,
    creation: bool,
    modified: bool,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<SourceIdentity> {
    if !creation && !modified {
        return Ok(expected.clone());
    }
    if !output.is_absolute() || !helper.is_absolute() || timeout.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid timestamp request",
        ));
    }
    source.assert_unchanged(cancel)?;
    let current = SourceSnapshot::capture_output(output, cancel)?;
    if !same_verified_output(&current.identity, expected) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Output changed before timestamp update",
        ));
    }
    let id = &source.identity;
    let mode = if creation && modified {
        "both"
    } else if creation {
        "creation"
    } else {
        "modified"
    };
    let args: Vec<OsString> = vec![
        "--copy-output-times".into(),
        source.path().as_os_str().into(),
        id.device.clone().into(),
        id.inode.clone().into(),
        id.size.to_string().into(),
        id.sha256.clone().into(),
        output.as_os_str().into(),
        expected.device.clone().into(),
        expected.inode.clone().into(),
        expected.size.to_string().into(),
        expected.sha256.clone().into(),
        mode.into(),
    ];
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid timestamp deadline"))?;
    crate::retry::retry_locked(cancel, || {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Timestamp update timed out",
            ));
        }
        run_tool(helper, &args, cancel, remaining)
            .map(|_| ())
            .map_err(|error| match error {
                ToolError::Cancelled => io::Error::new(io::ErrorKind::Interrupted, error),
                ToolError::TimedOut => io::Error::new(io::ErrorKind::TimedOut, error),
                ToolError::Failed { ref stderr, .. }
                    if [
                        "Cannot open source for dates",
                        "Cannot open output for dates",
                    ]
                    .iter()
                    .any(|prefix| {
                        [5, 32, 33]
                            .iter()
                            .any(|code| stderr.contains(&format!("{prefix} ({code})")))
                    }) =>
                {
                    io::Error::from_raw_os_error(32)
                }
                other => io::Error::other(other),
            })
    })?;
    let after = SourceSnapshot::capture_output(output, cancel)?;
    let next = &after.identity;
    if next.device != expected.device
        || next.inode != expected.inode
        || next.size != expected.size
        || next.sha256 != expected.sha256
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Output changed during timestamp update",
        ));
    }
    source.assert_unchanged(cancel)?;
    Ok(next.clone())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn copies_dates_without_changing_file_bytes() {
        use std::os::windows::fs::FileTimesExt;
        let helper = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/remove-original.exe");
        if !helper.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-times-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let output = root.join("output.jxl");
        fs::write(&source, b"source").unwrap();
        fs::write(&output, b"output").unwrap();
        let cancel = AtomicBool::new(false);
        let source_snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let output_snapshot = SourceSnapshot::capture(&output, &cancel).unwrap();
        // Sync clients can change creation/metadata time after stage capture.
        // Timestamp copying must still verify its identity and content.
        fs::OpenOptions::new().write(true).open(&output).unwrap().set_times(
            fs::FileTimes::new().set_created(std::time::UNIX_EPOCH + Duration::from_secs(1_500_000_000))
        ).unwrap();
        let result = copy_times(
            &source_snapshot,
            &output,
            &output_snapshot.identity,
            &helper,
            true,
            true,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(result.sha256, output_snapshot.identity.sha256);
        assert_eq!(fs::read(&source).unwrap(), b"source");
        assert_eq!(fs::read(&output).unwrap(), b"output");
        drop((source_snapshot, output_snapshot));
        fs::remove_dir_all(root).unwrap();
    }
}
