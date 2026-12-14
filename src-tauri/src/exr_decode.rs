//! Restricted EXR preparation for a future conversion pipeline.
//!
//! The caller must authorize the source and trusted tool paths. Scratch and
//! output are retained on all failures. This is not an IPC command, does not
//! publish outputs, and never authorizes operations on the original. The
//! Scratch ancestor handles are retained during preparation; individual
//! intermediate-file replacement races still require additional hardening.
//! RGB reference checks use ImageMagick's EXR decode and TrueColor conversion;
//! any differing transform is rejected, but matching outputs do not prove both
//! tools' shared OpenEXR library has interpreted the source correctly. Explicit
//! RGB layer selections remain unsupported until they can be checked by an
//! independent layer-aware decoder.
use crate::{
    exr_inspection::{inspect_header, verify_output_color, ExrError, Header, LinearColor},
    exr_samples::validate_pfm,
    process_runner::{run_tool, ToolOutput},
    source_identity::SourceSnapshot,
};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const MAX_HEADER: u64 = 1024 * 1024;
const MAX_TOOL_REPORT: usize = 63_999;

#[derive(Debug)]
pub enum PrepareError {
    Inspection(ExrError),
    Io(io::Error),
}
impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Inspection(value) => write!(f, "EXR inspection failed: {value:?}"),
            Self::Io(value) => write!(f, "EXR preparation failed: {value}"),
        }
    }
}
impl std::error::Error for PrepareError {}
impl From<io::Error> for PrepareError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

pub struct Tools<'a> {
    pub exr_helper: &'a Path,
    pub oiio: &'a Path,
    pub image_magick: &'a Path,
    pub decoder: &'a Path,
    pub inspector: &'a Path,
}

pub struct PreparedExr {
    pub scratch_directory: PathBuf,
    pub intermediate: PathBuf,
    pub header: Header,
    pub alpha_clamped: bool,
    pub encoder_arguments: Vec<String>,
    source: SourceSnapshot,
    output: SourceSnapshot,
    selected_layer: Option<String>,
    _scratch_guard: crate::output_commit::journal_io::LockedDirectory,
    _owned_stage: Option<crate::output_transaction::StagedOutput>,
    _verified_stage: Option<crate::output_transaction::VerifiedStage>,
    #[cfg(windows)]
    _source_pin: crate::source_identity::ReadPin,
    #[cfg(windows)]
    _output_pin: crate::source_identity::ReadPin,
}
impl PreparedExr {
    pub fn assert_layer(&self, layer: Option<&str>) -> io::Result<()> {
        if self.selected_layer.as_deref() != layer {
            return Err(data_error("EXR layer does not match prepared input"));
        }
        Ok(())
    }
    pub fn assert_source(&self, path: &Path, cancel: &AtomicBool) -> io::Result<()> {
        self.source.assert_unchanged(cancel)?;
        let supplied = SourceSnapshot::capture(path, cancel)?;
        if supplied.identity != self.source.identity {
            return Err(data_error("EXR source does not match prepared input"));
        }
        supplied.assert_unchanged(cancel)
    }
    /// Revalidate both identities immediately before any further processing.
    /// This still does not authorize publication or mutation of the source.
    pub fn assert_unchanged(&self, cancel: &AtomicBool) -> io::Result<()> {
        self.source.assert_unchanged(cancel)?;
        self.output.assert_unchanged(cancel)
    }
}
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
fn data_error(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn color_name(color: LinearColor) -> &'static str {
    match color {
        LinearColor::Srgb => "linear-srgb",
        LinearColor::AcesCg => "acescg",
        LinearColor::Rec2020 => "linear-rec2020",
        LinearColor::P3D65 => "linear-p3",
    }
}
fn invoke(
    executable: &Path,
    args: Vec<OsString>,
    deadline: Instant,
    cancel: &AtomicBool,
) -> io::Result<ToolOutput> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "EXR deadline expired",
        ));
    }
    let output = run_tool(executable, &args, cancel, remaining).map_err(io::Error::other)?;
    if output.stdout.len() > MAX_TOOL_REPORT || output.stderr.len() > MAX_TOOL_REPORT {
        return Err(data_error("EXR tool report too large"));
    }
    Ok(output)
}

/// Compare two validated PFM pixel streams without loading the image in memory.
/// Both decoders must produce the same float bits, including signed zero.
fn compare_pfm_files(
    first: &Path,
    second: &Path,
    width: u32,
    height: u32,
    cancel: &AtomicBool,
) -> io::Result<()> {
    let a = validate_pfm(File::open(first)?, width, height, cancel)?;
    let b = validate_pfm(File::open(second)?, width, height, cancel)?;
    let mut first = BufReader::new(File::open(first)?);
    let mut second = BufReader::new(File::open(second)?);
    fn skip_header(input: &mut impl Read) -> io::Result<()> {
        let (mut in_token, mut tokens) = (false, 0);
        for _ in 0..256 {
            let mut byte = [0];
            input.read_exact(&mut byte)?;
            if byte[0].is_ascii_whitespace() {
                if in_token {
                    tokens += 1;
                    in_token = false;
                    if tokens == 4 {
                        return Ok(());
                    }
                }
            } else {
                in_token = true;
            }
        }
        Err(data_error("PFM header too long"))
    }
    skip_header(&mut first)?;
    skip_header(&mut second)?;
    let count = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|n| n.checked_mul(12))
        .ok_or_else(|| data_error("EXR sample size overflow"))?;
    let mut remaining = count;
    let mut a_bytes = [0u8; 65536];
    let mut b_bytes = [0u8; 65536];
    while remaining > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "EXR sample comparison cancelled",
            ));
        }
        let len = remaining.min(a_bytes.len() as u64) as usize;
        first.read_exact(&mut a_bytes[..len])?;
        second.read_exact(&mut b_bytes[..len])?;
        for (left, right) in a_bytes[..len]
            .chunks_exact(4)
            .zip(b_bytes[..len].chunks_exact(4))
        {
            let x: [u8; 4] = left.try_into().unwrap();
            let y: [u8; 4] = right.try_into().unwrap();
            let x = if a.little_endian {
                u32::from_le_bytes(x)
            } else {
                u32::from_be_bytes(x)
            };
            let y = if b.little_endian {
                u32::from_le_bytes(y)
            } else {
                u32::from_be_bytes(y)
            };
            if x != y {
                return Err(data_error("Independent EXR RGB sample comparison failed"));
            }
        }
        remaining -= len as u64;
    }
    Ok(())
}

/// Prepare one EXR on a worker thread. `max_intermediate_bytes` is a caller
/// supplied per-job budget, not a replacement for live disk-space monitoring.
/// A selected layer is an explicit user choice; omitted channels remain in the
/// original and must be treated as protected by the eventual conversion flow.
pub fn prepare_exr(
    source: &Path,
    scratch_root: &Path,
    tools: Tools<'_>,
    assumption: Option<LinearColor>,
    selected_layer: Option<&str>,
    threads: u32,
    max_intermediate_bytes: u64,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<PreparedExr, PrepareError> {
    if !source.is_absolute()
        || !scratch_root.is_absolute()
        || ![
            tools.exr_helper,
            tools.oiio,
            tools.image_magick,
            tools.decoder,
            tools.inspector,
        ]
        .iter()
        .all(|p| p.is_absolute())
        || source
            .extension()
            .and_then(|s| s.to_str())
            .is_none_or(|s| !s.eq_ignore_ascii_case("exr"))
        || !(1..=64).contains(&threads)
        || max_intermediate_bytes == 0
        || timeout.is_zero()
    {
        return Err(invalid("Invalid EXR preparation request").into());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "EXR preparation cancelled").into());
    }
    let _root_guard = crate::output_commit::journal_io::LockedDirectory::open(scratch_root)?;
    let metadata = fs::symlink_metadata(scratch_root)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(invalid("Scratch root must be a real directory").into());
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid EXR deadline"))?;
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    #[cfg(windows)]
    let source_pin = source_snapshot.pin_read_only(cancel)?;
    let mut bytes = Vec::new();
    File::open(source)?
        .take(MAX_HEADER)
        .read_to_end(&mut bytes)?;
    let header =
        inspect_header(&bytes, assumption, selected_layer).map_err(PrepareError::Inspection)?;
    source_snapshot.assert_unchanged(cancel)?;
    // ImageMagick cannot unambiguously choose an explicit layered channel set.
    // Fail closed until an independent layer-aware decoder is available.
    if !header.alpha && selected_layer.is_some() {
        return Err(data_error(
            "Independent RGB verification for selected EXR layers is unavailable",
        )
        .into());
    }
    let required = u64::from(header.width)
        .checked_mul(u64::from(header.height))
        .and_then(|n| n.checked_mul(if header.alpha { 16 } else { 12 }))
        .and_then(|n| n.checked_add(256))
        .ok_or_else(|| invalid("EXR dimensions exceed resource budget"))?;
    let total_required = if header.alpha {
        required
    } else {
        required
            .checked_mul(2)
            .ok_or_else(|| invalid("EXR dimensions exceed resource budget"))?
    };
    if total_required > max_intermediate_bytes {
        return Err(invalid("EXR intermediate exceeds resource budget").into());
    }
    let scratch = scratch_root.join(format!("jxl-exr-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&scratch)?;
    let scratch_guard = crate::output_commit::journal_io::LockedDirectory::open(&scratch)?;
    let mut intermediate = scratch.join("decoded.pfm");
    let mut helper_args = vec![source.as_os_str().to_owned()];
    if let Some(layer) = selected_layer {
        helper_args.extend(["--layer".into(), layer.into()]);
    }
    if header.single_channel {
        helper_args.push("--single-channel".into());
    }
    let mut owned_stage = None;
    let mut verified_stage = None;
    let alpha_clamped = if header.alpha {
        helper_args.extend([
            "--color".into(),
            color_name(header.color).into(),
            "--stdout-jxl".into(),
        ]);
        let bytes = crate::process_runner::run_tool_binary(
            tools.exr_helper,
            &helper_args,
            cancel,
            deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(|| invalid("EXR deadline expired"))?,
            16 * 1024 * 1024,
        )
        .map_err(io::Error::other)?;
        if bytes.len() as u64 > max_intermediate_bytes {
            return Err(invalid("EXR alpha intermediate exceeds resource budget").into());
        }
        let stage =
            crate::output_transaction::StagedOutput::create(&scratch, &scratch.join("ownership"))?;
        stage.write_bounded(&bytes, 16 * 1024 * 1024, cancel)?;
        let verified = stage.capture_after_encoding(cancel)?;
        {
            use sha2::{Digest, Sha256};
            if verified.identity().sha256 != format!("{:x}", Sha256::digest(&bytes)) {
                return Err(data_error(
                    "EXR stdout stage differs from independently verified bytes",
                )
                .into());
            }
        }
        intermediate = stage.path().to_owned();
        verified_stage = Some(verified);
        owned_stage = Some(stage);
        false
    } else {
        let report = invoke(tools.exr_helper, helper_args, deadline, cancel)?;
        report
            .stdout
            .lines()
            .any(|line| line.trim() == "EXR_ALPHA_CLAMPED")
    };
    source_snapshot.assert_unchanged(cancel)?;
    let encoder_arguments;
    let output_snapshot = if header.alpha {
        let result = SourceSnapshot::capture(&intermediate, cancel)?;
        #[cfg(windows)]
        let _stage_pin = result.pin_read_only(cancel)?;
        if verified_stage
            .as_ref()
            .is_none_or(|verified| verified.identity() != &result.identity)
        {
            return Err(data_error("EXR alpha stage identity changed").into());
        }
        if result.identity.size == 0 || result.identity.size > max_intermediate_bytes {
            return Err(data_error("EXR alpha intermediate exceeds resource budget").into());
        }
        invoke(
            tools.decoder,
            vec![
                intermediate.as_os_str().to_owned(),
                "--disable_output".into(),
                "--num_threads=1".into(),
            ],
            deadline,
            cancel,
        )?;
        let report = invoke(
            tools.inspector,
            vec!["-v".into(), intermediate.as_os_str().to_owned()],
            deadline,
            cancel,
        )?;
        verify_output_color(
            &format!("{}\n{}", report.stdout, report.stderr),
            header.color,
        )
        .map_err(data_error)?;
        result.assert_unchanged(cancel)?;
        encoder_arguments = vec![
            "--premultiply=1".into(),
            "--strip_alpha=0".into(),
            "--intensity_target=80".into(),
        ];
        result
    } else {
        let prefix = selected_layer
            .filter(|s| !s.is_empty())
            .map(|s| format!("{s}."))
            .unwrap_or_default();
        let channels = if header.single_channel {
            "R,R,R".to_owned()
        } else {
            format!("{prefix}R,{prefix}G,{prefix}B")
        };
        let args: Vec<OsString> = vec![
            "--threads".into(),
            threads.to_string().into(),
            "--noautocc".into(),
            "--no-autopremult".into(),
            source.as_os_str().to_owned(),
            "--ch".into(),
            channels.into(),
            "--chnames".into(),
            "R,G,B".into(),
            "-d".into(),
            "float".into(),
            "-o".into(),
            intermediate.as_os_str().to_owned(),
        ];
        invoke(tools.oiio, args, deadline, cancel)?;
        let result = SourceSnapshot::capture(&intermediate, cancel)?;
        if result.identity.size == 0 || result.identity.size > max_intermediate_bytes {
            return Err(data_error("EXR PFM intermediate exceeds resource budget").into());
        }
        #[cfg(windows)]
        let _intermediate_pin = result.pin_read_only(cancel)?;
        validate_pfm(
            File::open(&intermediate)?,
            header.width,
            header.height,
            cancel,
        )?;
        let reference = scratch.join("reference.pfm");
        let mut magick_input = OsString::from("EXR:");
        magick_input.push(source.as_os_str());
        let mut magick_output = OsString::from("PFM:");
        magick_output.push(reference.as_os_str());
        let args: Vec<OsString> = vec![
            "-limit".into(),
            "thread".into(),
            threads.to_string().into(),
            "-limit".into(),
            "memory".into(),
            "512MiB".into(),
            "-limit".into(),
            "map".into(),
            "1GiB".into(),
            magick_input,
            "-define".into(),
            "quantum:format=floating-point".into(),
            "-depth".into(),
            "32".into(),
            "-type".into(),
            "TrueColor".into(),
            magick_output,
        ];
        invoke(tools.image_magick, args, deadline, cancel)?;
        source_snapshot.assert_unchanged(cancel)?;
        let reference_snapshot = SourceSnapshot::capture(&reference, cancel)?;
        #[cfg(windows)]
        let _reference_pin = reference_snapshot.pin_read_only(cancel)?;
        if reference_snapshot.identity.size == 0
            || reference_snapshot.identity.size > max_intermediate_bytes
            || result
                .identity
                .size
                .saturating_add(reference_snapshot.identity.size)
                > max_intermediate_bytes
        {
            return Err(data_error("EXR comparison intermediates exceed resource budget").into());
        }
        compare_pfm_files(
            &intermediate,
            &reference,
            header.width,
            header.height,
            cancel,
        )?;
        reference_snapshot.assert_unchanged(cancel)?;
        result.assert_unchanged(cancel)?;
        encoder_arguments = vec![
            "-x".into(),
            format!("color_space={}", header.color.encoding()),
            "--intensity_target=80".into(),
        ];
        result
    };
    source_snapshot.assert_unchanged(cancel)?;
    output_snapshot.assert_unchanged(cancel)?;
    #[cfg(windows)]
    let output_pin = output_snapshot.pin_read_only(cancel)?;
    Ok(PreparedExr {
        scratch_directory: scratch,
        intermediate,
        header,
        alpha_clamped,
        encoder_arguments,
        source: source_snapshot,
        output: output_snapshot,
        selected_layer: selected_layer.map(str::to_owned),
        _scratch_guard: scratch_guard,
        #[cfg(windows)]
        _source_pin: source_pin,
        #[cfg(windows)]
        _output_pin: output_pin,
        _owned_stage: owned_stage,
        _verified_stage: verified_stage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bin(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin")
            .join(name)
    }
    fn available() -> bool {
        [
            "exr-alpha.exe",
            "oiiotool.exe",
            "djxl.exe",
            "jxlinfo.exe",
            "imagemagick/magick.exe",
        ]
        .iter()
        .all(|name| bin(name).is_file())
    }
    fn tools<'a>(paths: &'a [PathBuf; 5]) -> Tools<'a> {
        Tools {
            exr_helper: &paths[0],
            oiio: &paths[1],
            image_magick: &paths[4],
            decoder: &paths[2],
            inspector: &paths[3],
        }
    }
    fn fixture(channels: &str) -> (PathBuf, PathBuf, [PathBuf; 5]) {
        let root =
            std::env::temp_dir().join(format!("jxl-exr-decode-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
        let paths = [
            bin("exr-alpha.exe"),
            bin("oiiotool.exe"),
            bin("djxl.exe"),
            bin("jxlinfo.exe"),
            bin("imagemagick/magick.exe"),
        ];
        let result = run_tool(
            &paths[1],
            &[
                "--create".into(),
                "2x2".into(),
                channels.into(),
                if channels == "4" {
                    "--fill:color=0.125,0.5,2.0,0.5".into()
                } else {
                    "--fill:color=0.125,0.5,2.0".into()
                },
                "2x2".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                source.as_os_str().into(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        assert!(result.stderr.is_empty(), "{}", result.stderr);
        (root, source, paths)
    }
    #[test]
    fn prepares_real_rgb_float_pfm_and_preserves_source() {
        if !available() {
            return;
        }
        let (root, source, paths) = fixture("3");
        let before = fs::read(&source).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            };
            let writer = fs::OpenOptions::new()
                .write(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
                .open(&source)
                .unwrap();
            assert!(prepare_exr(
                &source,
                &root,
                tools(&paths),
                Some(LinearColor::Srgb),
                None,
                1,
                1024 * 1024,
                Duration::from_secs(30),
                &AtomicBool::new(false)
            )
            .is_err());
            drop(writer);
        }
        let result = prepare_exr(
            &source,
            &root,
            tools(&paths),
            Some(LinearColor::Srgb),
            None,
            1,
            1024 * 1024,
            Duration::from_secs(30),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(!result.header.alpha);
        assert_eq!(result.intermediate.extension().unwrap(), "pfm");
        assert_eq!(
            result.encoder_arguments[1],
            "color_space=RGB_D65_SRG_Rel_Lin"
        );
        result.assert_unchanged(&AtomicBool::new(false)).unwrap();
        let reference = result.scratch_directory.join("reference.pfm");
        compare_pfm_files(
            &result.intermediate,
            &reference,
            2,
            2,
            &AtomicBool::new(false),
        )
        .unwrap();
        let pixels = fs::read(&result.intermediate).unwrap();
        let info = validate_pfm(&pixels[..], 2, 2, &AtomicBool::new(false)).unwrap();
        let start = pixels
            .iter()
            .enumerate()
            .filter(|(_, b)| **b == b'\n')
            .nth(2)
            .unwrap()
            .0
            + 1;
        let rgb: Vec<f32> = pixels[start..start + 12]
            .chunks_exact(4)
            .map(|bytes| {
                let bytes: [u8; 4] = bytes.try_into().unwrap();
                if info.little_endian {
                    f32::from_le_bytes(bytes)
                } else {
                    f32::from_be_bytes(bytes)
                }
            })
            .collect();
        assert_eq!(rgb, vec![0.125, 0.5, 2.0]);
        // Alter one finite float bit in the disposable intermediate. Exact
        // comparison and the retained identity must both reject the change.
        let mut encoded = fs::read(&result.intermediate).unwrap();
        let sample_offset = encoded.len() - 4;
        encoded[sample_offset] ^= 1;
        #[cfg(windows)]
        assert!(fs::write(&result.intermediate, &encoded).is_err());
        #[cfg(not(windows))]
        fs::write(&result.intermediate, encoded).unwrap();
        #[cfg(not(windows))]
        assert!(compare_pfm_files(
            &result.intermediate,
            &reference,
            2,
            2,
            &AtomicBool::new(false)
        )
        .is_err());
        #[cfg(not(windows))]
        assert!(result.assert_unchanged(&AtomicBool::new(false)).is_err());
        #[cfg(windows)]
        result.assert_unchanged(&AtomicBool::new(false)).unwrap();
        assert_eq!(before, fs::read(&source).unwrap());
        drop(result);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn prepares_real_rgba_float_jxl_and_preserves_source() {
        if !available() {
            return;
        }
        let (root, source, paths) = fixture("4");
        let before = fs::read(&source).unwrap();
        let result = prepare_exr(
            &source,
            &root,
            tools(&paths),
            Some(LinearColor::Srgb),
            None,
            1,
            1024 * 1024,
            Duration::from_secs(30),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(result.header.alpha);
        let other = root.join("other.exr");
        fs::copy(&source, &other).unwrap();
        assert!(result
            .assert_source(&source, &AtomicBool::new(false))
            .is_ok());
        assert!(result
            .assert_source(&other, &AtomicBool::new(false))
            .is_err());
        assert!(result.assert_layer(Some("other")).is_err());
        assert_eq!(result.intermediate.extension().unwrap(), "jxl");
        assert!(result.encoder_arguments.contains(&"--premultiply=1".into()));
        result.assert_unchanged(&AtomicBool::new(false)).unwrap();
        assert_eq!(before, fs::read(&source).unwrap());
        drop(result);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rgba_helper_stdout_is_bounded_and_bit_exact() {
        if !available() {
            return;
        }
        let (root, source, paths) = fixture("4");
        let cancel = AtomicBool::new(false);
        let before = fs::read(&source).unwrap();
        let args = vec![
            source.as_os_str().to_owned(),
            "--color".into(),
            "acescg".into(),
            "--stdout-jxl".into(),
        ];
        let bytes = crate::process_runner::run_tool_binary(
            &paths[0],
            &args,
            &cancel,
            Duration::from_secs(30),
            16 * 1024 * 1024,
        )
        .unwrap();
        assert!(bytes.len() > 16);
        let output = root.join("stdout.jxl");
        fs::write(&output, &bytes).unwrap();
        invoke(
            &paths[0],
            vec![
                source.as_os_str().into(),
                "--verify-jxl".into(),
                output.as_os_str().into(),
                "--exact-rgb".into(),
            ],
            Instant::now() + Duration::from_secs(30),
            &cancel,
        )
        .unwrap();
        assert!(crate::process_runner::run_tool_binary(
            &paths[0],
            &args,
            &cancel,
            Duration::from_secs(30),
            16
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn refuses_unreviewed_color_or_small_budget_without_creating_scratch() {
        if !available() {
            return;
        }
        let (root, source, paths) = fixture("3");
        let before = fs::read(&source).unwrap();
        assert!(matches!(
            prepare_exr(
                &source,
                &root,
                tools(&paths),
                None,
                None,
                1,
                1024 * 1024,
                Duration::from_secs(30),
                &AtomicBool::new(false)
            ),
            Err(PrepareError::Inspection(ExrError::NeedsColor))
        ));
        assert!(prepare_exr(
            &source,
            &root,
            tools(&paths),
            Some(LinearColor::Srgb),
            None,
            1,
            1,
            Duration::from_secs(30),
            &AtomicBool::new(false)
        )
        .is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(before, fs::read(&source).unwrap());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cancellation_does_not_create_scratch() {
        if !available() {
            return;
        }
        let (root, source, paths) = fixture("3");
        assert!(prepare_exr(
            &source,
            &root,
            tools(&paths),
            Some(LinearColor::Srgb),
            None,
            1,
            1024 * 1024,
            Duration::from_secs(30),
            &AtomicBool::new(true)
        )
        .is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicitly_selected_rgb_layer_is_rejected_until_independent_layer_decode_exists() {
        if !available() {
            return;
        }
        let (root, source, paths) = fixture("3");
        let before = fs::read(&source).unwrap();
        assert!(prepare_exr(
            &source,
            &root,
            tools(&paths),
            Some(LinearColor::Srgb),
            Some(""),
            1,
            1024 * 1024,
            Duration::from_secs(30),
            &AtomicBool::new(false)
        )
        .is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(fs::read(&source).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_nonfinite_rgb_and_out_of_range_alpha_without_touching_original() {
        if !available() {
            return;
        }
        for (channels, fill) in [
            ("3", "--fill:color=nan,0,0"),
            ("4", "--fill:color=0.2,0.3,0.4,1.5"),
        ] {
            let root =
                std::env::temp_dir().join(format!("jxl-exr-invalid-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let source = root.join("source.exr");
            let paths = [
                bin("exr-alpha.exe"),
                bin("oiiotool.exe"),
                bin("djxl.exe"),
                bin("jxlinfo.exe"),
                bin("imagemagick/magick.exe"),
            ];
            run_tool(
                &paths[1],
                &[
                    "--create".into(),
                    "2x2".into(),
                    channels.into(),
                    fill.into(),
                    "2x2".into(),
                    "-d".into(),
                    "float".into(),
                    "-o".into(),
                    source.as_os_str().into(),
                ],
                &AtomicBool::new(false),
                Duration::from_secs(30),
            )
            .unwrap();
            let before = fs::read(&source).unwrap();
            assert!(prepare_exr(
                &source,
                &root,
                tools(&paths),
                Some(LinearColor::Srgb),
                None,
                1,
                1024 * 1024,
                Duration::from_secs(30),
                &AtomicBool::new(false)
            )
            .is_err());
            assert_eq!(before, fs::read(&source).unwrap());
            fs::remove_dir_all(root).unwrap();
        }
    }
}
