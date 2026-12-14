//! Read-only 7-Zip archive verification foundation.
//!
//! This is not authorization to remove or move an original. The caller must
//! provide trusted executable and scratch-root paths; later operations must
//! independently revalidate held source/archive handles and protect against
//! directory replacement. Scratch directories are retained for later safe cleanup.

use crate::{process_runner::run_tool, source_identity::SourceSnapshot};
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[derive(Debug)]
pub struct VerifiedArchive {
    pub scratch_directory: PathBuf,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn tool(
    tool: &Path,
    args: Vec<OsString>,
    cancel: &AtomicBool,
    deadline: Instant,
) -> io::Result<String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Archive verification timed out",
        ));
    }
    run_tool(tool, &args, cancel, remaining)
        .map(|o| o.stdout)
        .map_err(io::Error::other)
}

/// Verify archive integrity, its complete member list, and the reconstructed
/// source bytes. The verified result alone does not authorize source removal.
pub fn verify_archive(
    archive: &Path,
    source: &Path,
    seven_zip: &Path,
    scratch_root: &Path,
    preview_name: Option<&str>,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<VerifiedArchive> {
    if ![archive, source, seven_zip, scratch_root]
        .iter()
        .all(|p| p.is_absolute())
        || timeout.is_zero()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected absolute paths and a positive timeout",
        ));
    }
    let source_name = source
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| invalid("Unsupported source name"))?;
    let valid_name = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && !s
                .chars()
                .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
    };
    if !valid_name(source_name)
        || preview_name.is_some_and(|n| !valid_name(n) || n.eq_ignore_ascii_case(source_name))
    {
        return Err(invalid("Invalid or ambiguous archive member name"));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid timeout"))?;
    let archive_identity = SourceSnapshot::capture(archive, cancel)?;
    let source_identity = SourceSnapshot::capture(source, cancel)?;
    let common = |command: &str| {
        vec![
            OsString::from(command),
            "-bd".into(),
            "--".into(),
            archive.as_os_str().into(),
        ]
    };
    tool(seven_zip, common("t"), cancel, deadline)?;
    let listing = tool(
        seven_zip,
        vec![
            "l".into(),
            "-slt".into(),
            "-ba".into(),
            "-sccUTF-8".into(),
            "--".into(),
            archive.as_os_str().into(),
        ],
        cancel,
        deadline,
    )?;
    // run_tool keeps a 64,000-byte tail; reject output that could be truncated.
    if listing.len() >= 64_000 {
        return Err(invalid("Archive listing is too large to verify"));
    }
    let mut names: Vec<&str> = listing
        .lines()
        .filter_map(|l| l.strip_prefix("Path = "))
        .collect();
    let mut expected = vec![source_name];
    if let Some(preview) = preview_name {
        expected.push(preview);
    }
    names.sort_unstable();
    expected.sort_unstable();
    if names != expected {
        return Err(invalid("Archive members do not match the expected files"));
    }
    let metadata = fs::symlink_metadata(scratch_root)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(invalid("Scratch root is not a directory"));
    }
    let scratch = scratch_root.join(format!("jxl-archive-verify-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&scratch)?;
    let output_argument = {
        let mut s = OsString::from("-o");
        s.push(&scratch);
        s
    };
    tool(
        seven_zip,
        vec![
            "e".into(),
            "-bd".into(),
            "-y".into(),
            "-spd".into(),
            output_argument,
            "--".into(),
            archive.as_os_str().into(),
            source_name.into(),
        ],
        cancel,
        deadline,
    )?;
    let extracted = scratch.join(source_name);
    let extracted_identity = SourceSnapshot::capture(&extracted, cancel)?;
    if source_identity.identity.size != extracted_identity.identity.size
        || source_identity.identity.sha256 != extracted_identity.identity.sha256
    {
        return Err(invalid("Archive content does not match the original"));
    }
    extracted_identity.assert_unchanged(cancel)?;
    source_identity.assert_unchanged(cancel)?;
    archive_identity.assert_unchanged(cancel)?;
    Ok(VerifiedArchive {
        scratch_directory: scratch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tool_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/7za.exe")
    }
    fn fixture() -> PathBuf {
        let root = std::env::temp_dir().join(format!("jxl-archive-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        root
    }
    fn archive(tool_path: &Path, root: &Path, files: &[&Path]) -> PathBuf {
        let target = root.join("archive.7z");
        let mut args: Vec<OsString> = vec![
            "a".into(),
            "-t7z".into(),
            "-bd".into(),
            target.as_os_str().into(),
            "--".into(),
        ];
        args.extend(files.iter().map(|p| p.as_os_str().into()));
        run_tool(
            tool_path,
            &args,
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        target
    }
    #[test]
    fn verifies_actual_archive_and_preserves_source() {
        let seven_zip = tool_path();
        if !seven_zip.is_file() {
            return;
        }
        let root = fixture();
        let source = root.join("source.bin");
        let content = b"original source data\x00\xff";
        fs::write(&source, content).unwrap();
        let archive = archive(&seven_zip, &root, &[&source]);
        let result = verify_archive(
            &archive,
            &source,
            &seven_zip,
            &root,
            None,
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(
            fs::read(result.scratch_directory.join("source.bin")).unwrap(),
            content
        );
        assert_eq!(fs::read(&source).unwrap(), content);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_extra_members_and_mismatched_contents() {
        let seven_zip = tool_path();
        if !seven_zip.is_file() {
            return;
        }
        let root = fixture();
        let source = root.join("source.bin");
        let extra = root.join("extra.bin");
        fs::write(&source, b"first").unwrap();
        fs::write(&extra, b"extra").unwrap();
        let archive = archive(&seven_zip, &root, &[&source, &extra]);
        assert!(verify_archive(
            &archive,
            &source,
            &seven_zip,
            &root,
            None,
            &AtomicBool::new(false),
            Duration::from_secs(30)
        )
        .is_err());
        fs::write(&source, b"second").unwrap();
        assert!(verify_archive(
            &archive,
            &source,
            &seven_zip,
            &root,
            Some("extra.bin"),
            &AtomicBool::new(false),
            Duration::from_secs(30)
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), b"second");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_damaged_archive_and_keeps_original() {
        let seven_zip = tool_path();
        if !seven_zip.is_file() {
            return;
        }
        let root = fixture();
        let source = root.join("source.bin");
        fs::write(&source, b"original").unwrap();
        let archive = archive(&seven_zip, &root, &[&source]);
        let mut data = fs::read(&archive).unwrap();
        data.truncate(data.len() / 2);
        fs::write(&archive, data).unwrap();
        assert!(verify_archive(
            &archive,
            &source,
            &seven_zip,
            &root,
            None,
            &AtomicBool::new(false),
            Duration::from_secs(30)
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
}
