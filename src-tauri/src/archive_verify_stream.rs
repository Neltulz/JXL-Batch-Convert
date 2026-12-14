//! Private bounded archive verification without extracted scratch leaves.
//! No authority to alter the original or publish output.
use crate::{process_runner::run_tool_binary_limited, source_identity::SourceSnapshot};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    io::{self, Write},
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
struct HashSink {
    digest: Sha256,
    bytes: u64,
}
impl Write for HashSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes = self
            .bytes
            .checked_add(buf.len() as u64)
            .ok_or_else(|| io::Error::other("Archive output overflow"))?;
        self.digest.update(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn tool(
    exe: &Path,
    args: &[OsString],
    cancel: &AtomicBool,
    deadline: Instant,
    max: usize,
) -> io::Result<Vec<u8>> {
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "Archive verification timed out"))?;
    run_tool_binary_limited(exe, args, cancel, remaining, max, 256 * 1024 * 1024)
        .map(|(v, _)| v)
        .map_err(io::Error::other)
}
/// Extraction is hashed as a bounded stream under source and archive pins.
pub fn verify(
    archive: &Path,
    source: &Path,
    seven_zip: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<()> {
    verify_with_preview(archive, source, None, seven_zip, cancel, timeout)
}
/// Verify exactly the original and, when supplied, the independently pinned
/// preview bytes. Additional archive members are rejected.
pub fn verify_with_preview(
    archive: &Path,
    source: &Path,
    preview: Option<&Path>,
    seven_zip: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<()> {
    if ![archive, source, seven_zip].iter().all(|p| p.is_absolute())
        || timeout.is_zero()
        || timeout > Duration::from_secs(7200)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid archive verification request",
        ));
    }
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| {
            !n.is_empty()
                && !n
                    .chars()
                    .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
        })
        .ok_or_else(|| io::Error::other("Invalid archive member"))?;
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    let source_pin = source_snapshot.pin_read_only(cancel)?;
    let preview_snapshot = preview
        .map(|path| {
            if !path.is_absolute() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid preview path",
                ));
            }
            let snapshot = SourceSnapshot::capture(path, cancel)?;
            let pin = snapshot.pin_read_only(cancel)?;
            Ok((snapshot, pin))
        })
        .transpose()?;
    let preview_name = preview
        .map(|path| {
            path.file_name()
                .and_then(|s| s.to_str())
                .filter(|n| {
                    !n.is_empty()
                        && !n
                            .chars()
                            .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
                })
                .ok_or_else(|| io::Error::other("Invalid preview member"))
        })
        .transpose()?;
    if preview_name.is_some_and(|v| v.eq_ignore_ascii_case(name)) {
        return Err(io::Error::other("Ambiguous archive members"));
    }
    let archive_snapshot = SourceSnapshot::capture(archive, cancel)?;
    let archive_pin = archive_snapshot.pin_read_only(cancel)?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::other("Invalid deadline"))?;
    tool(
        seven_zip,
        &[
            "t".into(),
            "-bd".into(),
            "--".into(),
            archive.as_os_str().into(),
        ],
        cancel,
        deadline,
        64000,
    )?;
    let listing = tool(
        seven_zip,
        &[
            "l".into(),
            "-slt".into(),
            "-ba".into(),
            "-sccUTF-8".into(),
            "--".into(),
            archive.as_os_str().into(),
        ],
        cancel,
        deadline,
        64000,
    )?;
    let text = std::str::from_utf8(&listing).map_err(io::Error::other)?;
    let mut names: Vec<_> = text
        .lines()
        .filter_map(|l| l.strip_prefix("Path = "))
        .collect();
    let mut expected = vec![name];
    if let Some(value) = preview_name {
        expected.push(value);
    }
    names.sort_unstable();
    expected.sort_unstable();
    if names != expected {
        return Err(io::Error::other("Archive members do not match"));
    }
    let mut members = vec![(name, &source_snapshot)];
    if let (Some(name), Some((snapshot, _))) = (preview_name, preview_snapshot.as_ref()) {
        members.push((name, snapshot));
    }
    for (member, snapshot) in members {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, "Archive verification timed out")
            })?;
        let mut sink = HashSink {
            digest: Sha256::new(),
            bytes: 0,
        };
        crate::stage_process::run_to_sink_limited(
            seven_zip,
            &[
                "x".into(),
                "-so".into(),
                "-bd".into(),
                "-spd".into(),
                "--".into(),
                archive.as_os_str().into(),
                member.into(),
            ],
            &mut sink,
            snapshot.identity.size.saturating_add(1).max(1),
            cancel,
            remaining,
            256 * 1024 * 1024,
        )
        .map_err(io::Error::other)?;
        let digest = format!("{:x}", sink.digest.finalize());
        if sink.bytes != snapshot.identity.size || digest != snapshot.identity.sha256 {
            return Err(io::Error::other("Archive content differs from source"));
        }
    }
    source_pin.assert_unchanged(cancel)?;
    if let Some((_, pin)) = preview_snapshot {
        pin.assert_unchanged(cancel)?;
    }
    archive_pin.assert_unchanged(cancel)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn verifies_both_original_and_exact_jxl_preview_members() {
        let root =
            std::env::temp_dir().join(format!("jxl-archive-preview-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let tool = bin.join("7za.exe");
        let encoder = bin.join("cjxl.exe");
        assert!(tool.is_file() && encoder.is_file());
        let source = root.join("source.bin");
        let png = root.join("preview.png");
        let preview = root.join("preview.jxl");
        let archive = root.join("result.7z");
        fs::write(&source, b"original").unwrap();
        {
            let mut e = png::Encoder::new(fs::File::create(&png).unwrap(), 2, 2);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.write_header()
                .unwrap()
                .write_image_data(&[123u8; 12])
                .unwrap();
        }
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &encoder,
            &[
                png.as_os_str().into(),
                preview.as_os_str().into(),
                "--num_threads=1".into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        crate::process_runner::run_tool(
            &tool,
            &[
                "a".into(),
                "-t7z".into(),
                archive.as_os_str().into(),
                "--".into(),
                source.as_os_str().into(),
                preview.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        verify_with_preview(
            &archive,
            &source,
            Some(&preview),
            &tool,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        fs::write(&preview, b"changed").unwrap();
        assert!(verify_with_preview(
            &archive,
            &source,
            Some(&preview),
            &tool,
            &cancel,
            Duration::from_secs(30)
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_archive_stdout_is_bounded_and_detects_wrong_content_and_members() {
        let root =
            std::env::temp_dir().join(format!("jxl-archive-stream-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/7za.exe");
        assert!(tool.is_file());
        let source = root.join("source.bin");
        let archive = root.join("fixture.7z");
        fs::write(&source, b"verified source content").unwrap();
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &tool,
            &[
                "a".into(),
                "-t7z".into(),
                archive.as_os_str().into(),
                "--".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        verify(&archive, &source, &tool, &cancel, Duration::from_secs(30)).unwrap();
        assert_eq!(fs::read(&source).unwrap(), b"verified source content");
        fs::write(&source, b"modified source content").unwrap();
        assert!(verify(&archive, &source, &tool, &cancel, Duration::from_secs(30)).is_err());
        fs::write(&source, b"verified source content").unwrap();
        let extra = root.join("extra.bin");
        fs::write(&extra, b"extra").unwrap();
        crate::process_runner::run_tool(
            &tool,
            &[
                "a".into(),
                archive.as_os_str().into(),
                "--".into(),
                extra.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        assert!(verify(&archive, &source, &tool, &cancel, Duration::from_secs(30)).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn large_source_streams_without_buffering_entire_file() {
        let root = std::env::temp_dir().join(format!("jxl-archive-bound-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("large.bin");
        fs::File::create(&source)
            .unwrap()
            .set_len(17 * 1024 * 1024)
            .unwrap();
        let archive = root.join("large.7z");
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/7za.exe");
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &tool,
            &[
                "a".into(),
                "-t7z".into(),
                archive.as_os_str().into(),
                "--".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(60),
        )
        .unwrap();
        verify(&archive, &source, &tool, &cancel, Duration::from_secs(60)).unwrap();
        assert!(source.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
