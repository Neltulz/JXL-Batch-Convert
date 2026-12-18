//! Private AVIF preparation foundation. Not an IPC or original-file action.
//! Scratch directories and source identity are held during decoding. External
//! decoder file growth is not hard-capped; this does not authorize publication.
#[cfg(any(test, not(windows)))]
use crate::process_runner::run_tool;
use crate::{
    avif_validation::{self, AvifInfo},
    png_metadata,
    source_identity::SourceSnapshot,
};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub struct PreparedAvif {
    pub scratch: PathBuf,
    pub intermediate: PathBuf,
    pub info: AvifInfo,
    source: SourceSnapshot,
    output: SourceSnapshot,
    _scratch_guard: crate::output_commit::journal_io::LockedDirectory,
    #[cfg(windows)]
    _source_pin: crate::source_identity::ReadPin,
    #[cfg(windows)]
    _output_pin: crate::source_identity::ReadPin,
}
impl PreparedAvif {
    pub fn assert_unchanged(&self, cancel: &AtomicBool) -> io::Result<()> {
        self.source.assert_unchanged(cancel)?;
        self.output.assert_unchanged(cancel)
    }
}
fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

/// Decode to a verified 16-bit PNG. The caller supplies a trusted executable,
/// authorized source, and app-owned scratch root. Failed scratch is retained.
pub fn prepare(
    source: &Path,
    scratch_root: &Path,
    decoder: &Path,
    threads: u32,
    max_bytes: u64,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<PreparedAvif> {
    if !source.is_absolute()
        || !scratch_root.is_absolute()
        || !decoder.is_absolute()
        || source
            .extension()
            .and_then(|v| v.to_str())
            .is_none_or(|v| !v.eq_ignore_ascii_case("avif"))
        || !(1..=64).contains(&threads)
        || max_bytes == 0
        || timeout.is_zero()
    {
        return Err(invalid("Invalid AVIF preparation request"));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "AVIF preparation cancelled",
        ));
    }
    let _root_guard = crate::output_commit::journal_io::LockedDirectory::open(scratch_root)?;
    let meta = fs::symlink_metadata(scratch_root)?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(invalid("Scratch root must be a real directory"));
    }
    let identity = SourceSnapshot::capture(source, cancel)?;
    // Reserve ample headroom for PNG overhead and metadata. This pixel limit
    // reduces expected decoder output but is not an OS-enforced file quota.
    let metadata_allowance = identity
        .identity
        .size
        .checked_mul(2)
        .and_then(|v| v.checked_add(65_536))
        .ok_or_else(|| invalid("AVIF budget overflow"))?;
    let pixels = max_bytes
        .checked_sub(metadata_allowance)
        .map(|v| v / 16)
        .filter(|v| *v > 0)
        .ok_or_else(|| invalid("AVIF budget is too small"))?
        .min(16_000_000);
    #[cfg(windows)]
    let source_pin = identity.pin_read_only(cancel)?;
    let scratch = scratch_root.join(format!("jxl-avif-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&scratch)?;
    let scratch_guard = crate::output_commit::journal_io::LockedDirectory::open(&scratch)?;
    #[cfg(windows)]
    crate::batch_staging::track_directory(&scratch, &scratch_guard)?;
    let output = scratch.join("decoded.png");
    #[cfg(windows)]
    let reserved = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&output)?
    };
    #[cfg(windows)]
    let reserved_identity = crate::source_identity::fingerprint(&reserved, cancel)?;
    #[cfg(windows)]
    crate::batch_staging::track_mutable_file(&output, &reserved_identity)?;
    let args = vec![
        "--size-limit".into(),
        pixels.to_string().into(),
        "--dimension-limit".into(),
        "16384".into(),
        "--depth".into(),
        "16".into(),
        "--jobs".into(),
        threads.to_string().into(),
        "--png-compress".into(),
        "0".into(),
        "--".into(),
        source.as_os_str().to_owned(),
        output.as_os_str().to_owned(),
    ];
    #[cfg(windows)]
    let report = {
        let (stdout, stderr) = crate::process_runner::run_tool_binary_limited(
            decoder,
            &args,
            cancel,
            timeout,
            64_000,
            512 * 1024 * 1024,
        )
        .map_err(io::Error::other)?;
        crate::process_runner::ToolOutput {
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr,
        }
    };
    #[cfg(not(windows))]
    let report = run_tool(decoder, &args, cancel, timeout).map_err(io::Error::other)?;
    if report.stdout.len() >= 64_000 || report.stderr.len() >= 16_000 {
        return Err(invalid("AVIF decoder report exceeds limit"));
    }
    identity.assert_unchanged(cancel)?;
    #[cfg(windows)]
    let decoded_identity = {
        let decoded = crate::source_identity::fingerprint(&reserved, cancel)?;
        if decoded.device != reserved_identity.device || decoded.inode != reserved_identity.inode {
            return Err(invalid("AVIF intermediate identity changed"));
        }
        decoded
    };
    // Keep an attributes-only, deny-delete handle across the handoff from the
    // decoder's shared-write reservation to a read-only pin.
    #[cfg(windows)]
    let _handoff = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&output)?
    };
    #[cfg(windows)]
    drop(reserved);
    let snapshot = SourceSnapshot::capture(&output, cancel)?;
    #[cfg(windows)]
    if snapshot.identity != decoded_identity {
        return Err(invalid("AVIF intermediate changed during handoff"));
    }
    #[cfg(windows)]
    crate::batch_staging::track_file(&output, &decoded_identity)?;
    #[cfg(windows)]
    let output_pin = snapshot.pin_read_only(cancel)?;
    if snapshot.identity.size == 0 || snapshot.identity.size > max_bytes {
        return Err(invalid("AVIF intermediate exceeds resource budget"));
    }
    let metadata = png_metadata::inspect(&output, cancel)?;
    let info =
        avif_validation::validate(&format!("{}\n{}", report.stdout, report.stderr), &metadata)
            .map_err(invalid)?;
    snapshot.assert_unchanged(cancel)?;
    identity.assert_unchanged(cancel)?;
    let _ = File::open(&output)?;
    Ok(PreparedAvif {
        scratch,
        intermediate: output,
        info,
        source: identity,
        output: snapshot,
        _scratch_guard: scratch_guard,
        #[cfg(windows)]
        _source_pin: source_pin,
        #[cfg(windows)]
        _output_pin: output_pin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_real_tagged_avif_and_preserves_source() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (magick, encoder, decoder) = (
            bin.join("imagemagick/magick.exe"),
            bin.join("avifenc.exe"),
            bin.join("avifdec.exe"),
        );
        if !magick.is_file() || !encoder.is_file() || !decoder.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-avif-decode-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let png = root.join("input.png");
        let source = root.join("source.avif");
        let cancel = AtomicBool::new(false);
        run_tool(
            &magick,
            &[
                "-size".into(),
                "2x2".into(),
                "xc:red".into(),
                png.as_os_str().to_owned(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        run_tool(
            &encoder,
            &[
                "--cicp".into(),
                "1/13/1".into(),
                png.as_os_str().to_owned(),
                source.as_os_str().to_owned(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
            let reserved_path = root.join("reserved.png");
            let reserved = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .open(&reserved_path)
                .unwrap();
            let before_id = crate::source_identity::fingerprint(&reserved, &cancel).unwrap();
            let result = run_tool(
                &decoder,
                &[
                    "--depth".into(),
                    "16".into(),
                    "--".into(),
                    source.as_os_str().into(),
                    reserved_path.as_os_str().into(),
                ],
                &cancel,
                Duration::from_secs(30),
            );
            assert!(
                result.is_ok(),
                "avifdec could not use reserved leaf: {result:?}"
            );
            let after_id = crate::source_identity::fingerprint(&reserved, &cancel).unwrap();
            assert_eq!(
                (before_id.device, before_id.inode),
                (after_id.device, after_id.inode)
            );
            assert!(fs::rename(&reserved_path, root.join("replaced.png")).is_err());
            drop(reserved);
        }
        let result = prepare(
            &source,
            &root,
            &decoder,
            1,
            1024 * 1024,
            Duration::from_secs(30),
            &cancel,
        )
        .unwrap();
        result.assert_unchanged(&cancel).unwrap();
        assert_eq!(fs::read(&source).unwrap(), before);
        assert!(result.intermediate.is_file());
        #[cfg(windows)]
        {
            assert!(fs::rename(&result.scratch, root.join("replaced-scratch")).is_err());
            assert!(fs::write(&source, b"tampered").is_err());
            assert!(fs::write(&result.intermediate, b"tampered").is_err());
        }
        drop(result);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn precancellation_does_not_create_scratch() {
        let root = std::env::temp_dir().join(format!("jxl-avif-decode-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.avif");
        fs::write(&source, b"original").unwrap();
        assert!(prepare(
            &source,
            &root,
            &root.join("decoder.exe"),
            1,
            1024,
            Duration::from_secs(1),
            &AtomicBool::new(true)
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_file(source).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn decoder_failure_retains_original_and_scratch() {
        let root = std::env::temp_dir().join(format!("jxl-avif-decode-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.avif");
        fs::write(&source, b"original").unwrap();
        assert!(prepare(
            &source,
            &root,
            &root.join("missing.exe"),
            1,
            1024 * 1024,
            Duration::from_secs(1),
            &AtomicBool::new(false)
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        fs::remove_dir_all(root).unwrap();
    }
}
