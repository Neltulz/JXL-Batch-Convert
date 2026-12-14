//! Experimental protected-original archive creation. This module does not
//! publish an archive or move/delete its source. Scratch output is retained
//! until an explicit, identity-guarded cleanup after verified publication.
//!
//! 7za cannot create 7z to stdout or update a delete-pinned empty archive.
//! Creation therefore uses a random ACL-restricted directory held against
//! replacement, then pins and stream-verifies the archive. A same-user process
//! or pre-existing handle can still race the initial pathname creation.
#[cfg(any(test, not(windows)))]
use crate::archive_verify::verify_archive;
#[cfg(not(windows))]
use crate::process_runner::run_tool;
use crate::{archive_verify::VerifiedArchive, source_identity::SourceSnapshot};
use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
#[cfg(windows)]
type ArchivePin = crate::source_identity::ReadPin;
#[cfg(not(windows))]
type ArchivePin = ();

#[derive(Clone, Copy)]
pub enum Compression {
    Store,
    Fastest,
    Fast,
    Normal,
    Maximum,
    Ultra,
}
impl Compression {
    fn level(self) -> u8 {
        match self {
            Self::Store => 0,
            Self::Fastest => 1,
            Self::Fast => 3,
            Self::Normal => 5,
            Self::Maximum => 7,
            Self::Ultra => 9,
        }
    }
}

/// This is a verified temporary archive, not authority to alter an original.
pub struct StagedArchive {
    pub directory: PathBuf,
    pub archive: PathBuf,
    pub preview: Option<PathBuf>,
    pub verification: Option<VerifiedArchive>,
    #[cfg(windows)]
    _archive_pin: crate::source_identity::ReadPin,
    #[cfg(windows)]
    _preview_pin: Option<crate::source_identity::ReadPin>,
    #[cfg(windows)]
    _scratch_guard: crate::restricted_scratch::RestrictedScratch,
}
#[cfg(windows)]
impl StagedArchive {
    pub fn cleanup(self, protected: &[crate::source_identity::SourceIdentity]) -> io::Result<()> {
        let Self {
            _archive_pin,
            _preview_pin,
            _scratch_guard,
            ..
        } = self;
        drop(_archive_pin);
        drop(_preview_pin);
        _scratch_guard.cleanup(protected)
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn safe_member(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.encode_utf16().count() <= 255
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
}

/// Create a uniquely named, unpublished 7z archive and independently extract
/// and compare the original bytes. Does not remove source or scratch files.
/// Call only on a worker thread with authorized paths and a trusted 7-Zip tool.
pub fn create_archive(
    source: &Path,
    seven_zip: &Path,
    scratch_root: &Path,
    level: Compression,
    threads: u8,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<StagedArchive> {
    create_archive_with_preview(
        source,
        None,
        seven_zip,
        scratch_root,
        level,
        threads,
        cancel,
        timeout,
    )
}

pub fn create_archive_with_preview(
    source: &Path,
    preview: Option<&Path>,
    seven_zip: &Path,
    scratch_root: &Path,
    level: Compression,
    threads: u8,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<StagedArchive> {
    if ![source, seven_zip, scratch_root]
        .iter()
        .all(|p| p.is_absolute())
        || !(1..=16).contains(&threads)
        || timeout.is_zero()
        || timeout > Duration::from_secs(2 * 60 * 60)
    {
        return Err(invalid("Invalid archive creation request"));
    }
    if !source
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(safe_member)
    {
        return Err(invalid("Invalid archive member name"));
    }
    let _preview_name = preview
        .map(|p| {
            if !p.is_absolute() {
                return Err(invalid("Invalid preview path"));
            }
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| safe_member(n))
                .ok_or_else(|| invalid("Invalid preview name"))?;
            if source
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(name))
            {
                return Err(invalid("Ambiguous archive member names"));
            }
            Ok(name)
        })
        .transpose()?;
    #[cfg(windows)]
    let preview_pin = preview
        .map(|p| {
            let snapshot = SourceSnapshot::capture(p, cancel)?;
            snapshot.pin_read_only(cancel)
        })
        .transpose()?;
    let root_metadata = fs::symlink_metadata(scratch_root)?;
    if !root_metadata.is_dir() || root_metadata.file_type().is_symlink() {
        return Err(invalid("Scratch root is not a real directory"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if root_metadata.file_attributes() & 0x400 != 0 {
            return Err(invalid("Scratch root is a reparse point"));
        }
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid timeout"))?;
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    #[cfg(windows)]
    let source_pin = snapshot.pin_read_only(cancel)?;
    #[cfg(windows)]
    let mut scratch_guard = crate::restricted_scratch::RestrictedScratch::create(scratch_root)?;
    #[cfg(windows)]
    let directory = scratch_guard.path.clone();
    #[cfg(not(windows))]
    let directory = {
        let path = scratch_root.join(format!("jxl-archive-create-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path)?;
        path
    };
    let archive = directory.join("original.7z");
    let mut args: Vec<OsString> = vec![
        "a".into(),
        "-t7z".into(),
        format!("-mx={}", level.level()).into(),
    ];
    if level.level() != 0 {
        args.push("-m0=lzma2".into());
    }
    args.extend([
        format!("-mmt={threads}").into(),
        "-bd".into(),
        "-sse".into(),
        "-ssp".into(),
        "-spd".into(),
        archive.as_os_str().into(),
        "--".into(),
        source.as_os_str().into(),
    ]);
    if let Some(path) = preview {
        args.push(path.as_os_str().into());
    }
    let attempt = || -> io::Result<(Option<VerifiedArchive>, ArchivePin)> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Archive creation timed out",
            ));
        }
        #[cfg(windows)]
        crate::process_runner::run_tool_binary_limited(
            seven_zip,
            &args,
            cancel,
            remaining,
            64000,
            256 * 1024 * 1024,
        )
        .map_err(io::Error::other)?;
        #[cfg(not(windows))]
        run_tool(seven_zip, &args, cancel, remaining).map_err(io::Error::other)?;
        let output = OpenOptions::new().read(true).write(true).open(&archive)?;
        output.sync_all()?;
        drop(output);
        let archive_snapshot = SourceSnapshot::capture(&archive, cancel)?;
        #[cfg(windows)]
        let archive_pin = archive_snapshot.pin_read_only(cancel)?;
        #[cfg(not(windows))]
        let archive_pin = ();
        snapshot.assert_unchanged(cancel)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Archive verification timed out",
            ));
        }
        #[cfg(not(windows))]
        let result = verify_archive(
            &archive,
            source,
            seven_zip,
            scratch_root,
            _preview_name,
            cancel,
            remaining,
        )?;
        #[cfg(windows)]
        crate::archive_verify_stream::verify_with_preview(
            &archive, source, preview, seven_zip, cancel, remaining,
        )?;
        archive_snapshot.assert_unchanged(cancel)?;
        snapshot.assert_unchanged(cancel)?;
        #[cfg(windows)]
        source_pin.assert_unchanged(cancel)?;
        #[cfg(windows)]
        if let Some(pin) = &preview_pin {
            pin.assert_unchanged(cancel)?;
        }
        Ok((
            #[cfg(not(windows))]
            Some(result),
            #[cfg(windows)]
            None,
            archive_pin,
        ))
    };
    let (verification, archive_pin) = attempt().map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "{e}; original retained, scratch retained at {}",
                directory.display()
            ),
        )
    })?;
    #[cfg(windows)]
    {
        archive_pin.assert_unchanged(cancel)?;
        let snapshot = SourceSnapshot::capture(&archive, cancel)?;
        scratch_guard.register(&archive, &snapshot.identity)?;
        scratch_guard.seal()?;
    }
    Ok(StagedArchive {
        directory,
        archive,
        preview: preview.map(Path::to_owned),
        verification,
        #[cfg(windows)]
        _archive_pin: archive_pin,
        #[cfg(windows)]
        _preview_pin: preview_pin,
        #[cfg(windows)]
        _scratch_guard: scratch_guard,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("jxl-archive-create-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        dir
    }
    fn tool() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/7za.exe")
    }
    #[test]
    fn archive_roundtrip_keeps_source_and_returns_unpublished_file() {
        let tool = tool();
        if !tool.is_file() {
            eprintln!("7za unavailable; optional test skipped");
            return;
        }
        let root = fixture();
        let source = root.join("photo source.png");
        fs::write(&source, b"original bytes\0\xff").unwrap();
        let result = create_archive(
            &source,
            &tool,
            &root,
            Compression::Fast,
            1,
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        assert!(result.archive.is_file());
        assert_eq!(fs::read(&source).unwrap(), b"original bytes\0\xff");
        drop(result);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn tool_failure_retains_source_and_reports_scratch() {
        let root = fixture();
        let source = root.join("image.png");
        fs::write(&source, b"input").unwrap();
        let error = create_archive(
            &source,
            &root.join("missing.exe"),
            &root,
            Compression::Ultra,
            2,
            &AtomicBool::new(false),
            Duration::from_secs(2),
        )
        .err()
        .unwrap();
        assert!(error.to_string().contains("scratch retained"));
        assert_eq!(fs::read(&source).unwrap(), b"input");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn changed_original_does_not_verify_against_archive() {
        let tool = tool();
        if !tool.is_file() {
            eprintln!("7za unavailable; optional test skipped");
            return;
        }
        let root = fixture();
        let source = root.join("input.png");
        fs::write(&source, b"input before").unwrap();
        let result = create_archive(
            &source,
            &tool,
            &root,
            Compression::Fast,
            1,
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        fs::write(&source, b"changed bytes").unwrap();
        assert!(verify_archive(
            &result.archive,
            &source,
            &tool,
            &root,
            None,
            &AtomicBool::new(false),
            Duration::from_secs(30)
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), b"changed bytes");
        assert!(result.archive.is_file());
        drop(result);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_invalid_request_before_creating_scratch() {
        let root = fixture();
        let source = root.join("input.png");
        fs::write(&source, b"input").unwrap();
        assert!(create_archive(
            &source,
            &tool(),
            &root,
            Compression::Fast,
            0,
            &AtomicBool::new(false),
            Duration::from_secs(1)
        )
        .is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(fs::read(&source).unwrap(), b"input");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn validates_member_names() {
        assert!(!safe_member("../danger"));
        assert!(!safe_member("a\nb"));
        assert!(!safe_member("name."));
        assert!(safe_member("normal name.iff"));
    }
}
