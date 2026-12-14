//! JPEG XR preparation foundation. No original is modified and no temporary
//! is automatically removed. Callers must not publish or act on an original
//! without independent output verification and guarded filesystem actions.
//!
//! Scratch use is estimated before decoding and checked afterwards; this is
//! not a hard filesystem quota while the trusted native decoder is running.
use crate::{process_runner::run_tool, source_identity::SourceSnapshot};
use serde::Deserialize;
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JxrInfo {
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub linear: bool,
    pub has_icc: bool,
}

pub struct PreparedJxr {
    pub info: JxrInfo,
    pub directory: PathBuf,
    pub decoded_path: PathBuf,
    pub icc_path: Option<PathBuf>,
    pub encoder_arguments: Vec<OsString>,
    pub source: SourceSnapshot,
    pub decoded: SourceSnapshot,
    pub icc: Option<SourceSnapshot>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn run(
    decoder: &Path,
    args: &[OsString],
    cancel: &AtomicBool,
    deadline: Instant,
) -> io::Result<String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "JPEG XR decoder timed out",
        ));
    }
    run_tool(decoder, args, cancel, remaining)
        .map(|o| o.stdout)
        .map_err(io::Error::other)
}
fn info_from_json(output: &str) -> io::Result<JxrInfo> {
    let info: JxrInfo = serde_json::from_str(output.trim())
        .map_err(|_| invalid("Invalid JPEG XR decoder metadata"))?;
    let pixels = (info.width as u64)
        .checked_mul(info.height as u64)
        .ok_or_else(|| invalid("Invalid JPEG XR dimensions"))?;
    if info.width == 0
        || info.height == 0
        || info.width > 65535
        || info.height > 65535
        || pixels > 268_435_456
        || !(1..=32).contains(&info.bit_depth)
        || (!info.linear && info.bit_depth > 16)
    {
        return Err(invalid("Unsupported JPEG XR precision or dimensions"));
    }
    Ok(info)
}
fn check_root(root: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(root)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(invalid("Scratch root is not a directory"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(invalid("Scratch root is a reparse point"));
        }
    }
    Ok(())
}

fn validate_intermediate(
    header: &[u8],
    size: u64,
    info: &JxrInfo,
    preview: bool,
) -> io::Result<()> {
    let (width, height) = if info.linear {
        if !header.starts_with(b"PF\n") {
            return Err(invalid("Invalid floating-point JPEG XR intermediate"));
        }
        let end_dimensions = header[3..]
            .iter()
            .position(|b| *b == b'\n')
            .map(|n| n + 3)
            .ok_or_else(|| invalid("Invalid PFM dimensions"))?;
        let dimensions = std::str::from_utf8(&header[3..end_dimensions])
            .map_err(|_| invalid("Invalid PFM dimensions"))?;
        let (width, height) = dimensions
            .split_once(' ')
            .ok_or_else(|| invalid("Invalid PFM dimensions"))?;
        let width: u32 = width
            .parse()
            .map_err(|_| invalid("Invalid PFM dimensions"))?;
        let height: u32 = height
            .parse()
            .map_err(|_| invalid("Invalid PFM dimensions"))?;
        let scale = b"-1.0\n";
        let start_pixels = end_dimensions + 1 + scale.len();
        if header.get(end_dimensions + 1..start_pixels) != Some(scale.as_slice()) {
            return Err(invalid("Invalid PFM byte order or scale"));
        }
        let expected = (width as u64)
            .checked_mul(height as u64)
            .and_then(|v| v.checked_mul(12))
            .and_then(|v| v.checked_add(start_pixels as u64))
            .ok_or_else(|| invalid("Invalid PFM size"))?;
        if expected != size {
            return Err(invalid("Incomplete floating-point JPEG XR intermediate"));
        }
        (width, height)
    } else {
        if header.len() < 29
            || &header[..8] != b"\x89PNG\r\n\x1a\n"
            || &header[12..16] != b"IHDR"
            || header[24] != 16
            || header[25] != 6
        {
            return Err(invalid("Invalid 16-bit JPEG XR PNG intermediate"));
        }
        (
            u32::from_be_bytes(header[16..20].try_into().unwrap()),
            u32::from_be_bytes(header[20..24].try_into().unwrap()),
        )
    };
    if width == 0
        || height == 0
        || (preview && (width > 192 || height > 192 || width > info.width || height > info.height))
        || (!preview && (width != info.width || height != info.height))
    {
        return Err(invalid("JPEG XR intermediate dimensions do not match"));
    }
    Ok(())
}
/// Decode to a unique scratch directory after validating source and metadata.
/// This does not authorize original-file actions, and retains scratch on error.
pub fn prepare(
    source: &Path,
    decoder: &Path,
    scratch_root: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
    max_scratch_bytes: u64,
    preview: bool,
) -> io::Result<PreparedJxr> {
    if ![source, decoder, scratch_root]
        .iter()
        .all(|p| p.is_absolute())
        || timeout.is_zero()
        || timeout > Duration::from_secs(120)
        || max_scratch_bytes == 0
        || max_scratch_bytes > 16 * 1024 * 1024 * 1024
        || !source
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "jxr" | "wdp" | "hdp"))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid JPEG XR preparation request",
        ));
    }
    check_root(scratch_root)?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid timeout"))?;
    let source_identity = SourceSnapshot::capture(source, cancel)?;
    let first = run(decoder, &[source.as_os_str().into()], cancel, deadline)?;
    let info = info_from_json(&first)?;
    source_identity.assert_unchanged(cancel)?;
    let pixels = if preview {
        (info.width.min(192) as u64) * (info.height.min(192) as u64)
    } else {
        info.width as u64 * info.height as u64
    };
    let estimate = pixels
        .checked_mul(16)
        .and_then(|v| v.checked_add(16 * 1024 * 1024))
        .ok_or_else(|| invalid("JPEG XR scratch estimate overflow"))?;
    if estimate > max_scratch_bytes {
        return Err(io::Error::new(
            io::ErrorKind::OutOfMemory,
            "JPEG XR scratch budget is insufficient",
        ));
    }
    let directory = scratch_root.join(format!("jxl-jxr-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&directory)?;
    let decoded_path = directory.join(if info.linear {
        "decoded.pfm"
    } else {
        "decoded.png"
    });
    let icc_path = directory.join("source.icc");
    let attempt = || -> io::Result<(SourceSnapshot, Option<SourceSnapshot>)> {
        let mut args: Vec<OsString> = vec![
            source.as_os_str().into(),
            decoded_path.as_os_str().into(),
            icc_path.as_os_str().into(),
        ];
        if preview {
            args.push("--preview".into());
        }
        let second = info_from_json(&run(decoder, &args, cancel, deadline)?)?;
        if info != second {
            return Err(invalid("JPEG XR metadata changed during decoding"));
        }
        source_identity.assert_unchanged(cancel)?;
        let decoded = SourceSnapshot::capture(&decoded_path, cancel)?;
        if decoded.identity.size == 0 || decoded.identity.size > max_scratch_bytes {
            return Err(invalid("JPEG XR intermediate exceeds scratch budget"));
        }
        let mut header = Vec::new();
        File::open(&decoded_path)?
            .take(128)
            .read_to_end(&mut header)?;
        validate_intermediate(&header, decoded.identity.size, &info, preview)?;
        let icc = if info.linear && info.has_icc {
            let icc = SourceSnapshot::capture(&icc_path, cancel)?;
            if icc.identity.size == 0
                || icc.identity.size > 16 * 1024 * 1024
                || icc.identity.size.saturating_add(decoded.identity.size) > max_scratch_bytes
            {
                return Err(invalid("Invalid or oversized JPEG XR profile"));
            }
            Some(icc)
        } else {
            if icc_path.exists() {
                return Err(invalid("Unexpected JPEG XR profile file"));
            }
            None
        };
        decoded.assert_unchanged(cancel)?;
        source_identity.assert_unchanged(cancel)?;
        Ok((decoded, icc))
    };
    let (decoded, icc) = attempt().map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "{e}; original and scratch retained at {}",
                directory.display()
            ),
        )
    })?;
    let encoder_arguments = if !info.linear {
        vec![]
    } else if icc.is_some() {
        let mut icc_argument = OsString::from("icc_pathname=");
        icc_argument.push(&icc_path);
        vec!["-x".into(), icc_argument]
    } else {
        vec![
            "-x".into(),
            "color_space=RGB_D65_SRG_Rel_Lin".into(),
            "--intensity_target=80".into(),
        ]
    };
    Ok(PreparedJxr {
        info,
        directory,
        decoded_path,
        icc_path: icc.as_ref().map(|_| icc_path),
        encoder_arguments,
        source: source_identity,
        decoded,
        icc,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jxl-jxr-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        dir
    }
    fn decoder() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/jxr-decode.exe")
    }
    fn fixture_bytes(name: &str) -> &'static [u8] {
        match name {
            "sdr8" => include_bytes!("../../tests/fixtures/jxr/sdr8.jxr"),
            "hdr32" => include_bytes!("../../tests/fixtures/jxr/hdr32.jxr"),
            _ => unreachable!(),
        }
    }
    #[test]
    fn parses_metadata_strictly() {
        assert!(info_from_json(
            r#"{"width":4,"height":2,"bitDepth":8,"linear":false,"hasIcc":false}"#
        )
        .is_ok());
        assert!(info_from_json(
            r#"{"width":0,"height":2,"bitDepth":8,"linear":false,"hasIcc":false}"#
        )
        .is_err());
        assert!(info_from_json(
            r#"{"width":4,"height":2,"bitDepth":33,"linear":false,"hasIcc":false}"#
        )
        .is_err());
    }
    #[test]
    fn rejects_truncated_and_wrong_dimension_intermediates() {
        let info = JxrInfo {
            width: 4,
            height: 2,
            bit_depth: 32,
            linear: true,
            has_icc: false,
        };
        let header = b"PF\n4 2\n-1.0\n";
        assert!(
            validate_intermediate(header, header.len() as u64 + 4 * 2 * 12, &info, false).is_ok()
        );
        assert!(validate_intermediate(header, header.len() as u64 + 1, &info, false).is_err());
        assert!(validate_intermediate(
            b"PF\n4 3\n-1.0\n",
            header.len() as u64 + 4 * 3 * 12,
            &info,
            false
        )
        .is_err());
    }
    #[test]
    fn decodes_integer_and_float_fixtures_without_modifying_sources() {
        let tool = decoder();
        if !tool.is_file() {
            eprintln!("jxr decoder unavailable; optional test skipped");
            return;
        }
        for (name, linear) in [("sdr8", false), ("hdr32", true)] {
            let root = fixture();
            let source = root.join(format!("{name}.jxr"));
            let original = fixture_bytes(name);
            fs::write(&source, original).unwrap();
            let result = prepare(
                &source,
                &tool,
                &root,
                &AtomicBool::new(false),
                Duration::from_secs(30),
                32 * 1024 * 1024,
                false,
            )
            .unwrap();
            assert_eq!(result.info.linear, linear);
            assert!(result.decoded_path.is_file());
            assert_eq!(fs::read(&source).unwrap(), original);
            drop(result);
            fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    fn insufficient_budget_and_missing_decoder_preserve_input() {
        let root = fixture();
        let source = root.join("input.jxr");
        let original = fixture_bytes("sdr8");
        fs::write(&source, original).unwrap();
        let tool = decoder();
        if tool.is_file() {
            assert!(prepare(
                &source,
                &tool,
                &root,
                &AtomicBool::new(false),
                Duration::from_secs(30),
                1,
                false
            )
            .is_err());
        }
        assert!(prepare(
            &source,
            &root.join("missing.exe"),
            &root,
            &AtomicBool::new(false),
            Duration::from_secs(1),
            32 * 1024 * 1024,
            false
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), original);
        fs::remove_dir_all(root).unwrap();
    }
}
