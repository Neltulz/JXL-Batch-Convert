//! Restricted, unpublished conversion experiment for explicitly tagged
//! 8/16-bit grayscale, grayscale-alpha, RGB and RGBA, or indexed PNGs. This does not commit output or authorize original-file actions.
//!
//! The tool paths must be selected and trusted by the caller. Stage and source
//! identities are checked around the encoder and independent decoder/inspector.
//! The current staging and process runner modules still have documented race
//! and process-tree limitations; this is not ready for production use.

mod png_metadata;
#[cfg(windows)]
mod webp_animation;
#[cfg(windows)]
mod gif_animation;

use crate::{
    encoder_arguments::{encoder_arguments, EncoderSettings, OutputBitDepth},
    output_transaction::{StagedOutput, VerifiedStage},
    process_runner::run_tool,
    source_identity::{SourceIdentity, SourceSnapshot},
    verification::{verify_original_eligibility, SourceInfo},
};
use std::{
    ffi::OsString,
    fs::File,
    io::{self, Read},
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[cfg(windows)]
#[path = "still_conversion.rs"]
pub(crate) mod still;

const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

fn write_intermediate_png(
    path: &Path,
    bytes: &[u8],
    cancel: &AtomicBool,
) -> io::Result<SourceSnapshot> {
    use std::io::Write;
    let directory = crate::output_commit::journal_io::LockedDirectory::open(
        path.parent().ok_or_else(|| invalid("Missing PNG scratch directory"))?,
    )?;
    let mut file = directory.create_new(path)?;
    let created = crate::source_identity::fingerprint(&file, cancel)?;
    #[cfg(windows)]
    crate::batch_staging::track_mutable_file(path, &created)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    let snapshot = SourceSnapshot::capture(path, cancel)?;
    if snapshot.identity.device != created.device || snapshot.identity.inode != created.inode {
        return Err(invalid("PNG intermediate replaced during handoff"));
    }
    #[cfg(windows)]
    crate::batch_staging::track_file(path, &snapshot.identity)?;
    Ok(snapshot)
}

/// Narrow pixel-lossless JFIF conversion with an explicit sRGB assumption.
/// The marker parser rejects ancillary content; an independent JPEG decoder
/// supplies bounded RGB samples which must exactly match an independent JXL
/// decode before a conversion capability is returned.
pub fn convert_jfif_pixels_lossless(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    tools: Tools<'_>,
    reference_decoder: &Path,
    explicit_srgb: bool,
    cancel: &AtomicBool,
    timeout: Duration,
    expected: &SourceIdentity,
) -> io::Result<ConvertedStage> {
    convert_jfif_pixels_with_limit(
        source,
        destination_dir,
        journal_dir,
        tools,
        reference_decoder,
        explicit_srgb,
        cancel,
        timeout,
        expected,
        3,
        None,
    )
}
pub(crate) fn convert_jfif_pixels_with_limit(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    tools: Tools<'_>,
    reference_decoder: &Path,
    explicit_srgb: bool,
    cancel: &AtomicBool,
    timeout: Duration,
    expected: &SourceIdentity,
    effort: u8,
    output_limit: Option<u64>,
) -> io::Result<ConvertedStage> {
    if !(1..=9).contains(&effort) || !explicit_srgb
        || !source.is_absolute()
        || !reference_decoder.is_absolute()
        || source.extension().and_then(|v| v.to_str()).is_none_or(|v| {
            !matches!(
                v.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "jpe" | "jfif"
            )
        })
    {
        return Err(invalid(
            "JFIF conversion requires explicit sRGB and an absolute JPEG source",
        ));
    }
    let source_text = source
        .to_str()
        .filter(|v| !v.contains(['[', ']', '%', '\r', '\n']))
        .ok_or_else(|| invalid("JPEG path is ambiguous for the reference decoder"))?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "JPEG conversion timed out"))
    };
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if snapshot.identity != *expected {
        return Err(invalid("JPEG source changed since acceptance"));
    }
    let info = crate::jpeg_inspection::inspect(source)?;
    let bytes = usize::from(info.width)
        .checked_mul(usize::from(info.height))
        .and_then(|n| n.checked_mul(3))
        .filter(|n| *n > 0 && *n <= 12 * 1024 * 1024)
        .ok_or_else(|| invalid("JPEG samples exceed verification budget"))?;
    snapshot.assert_unchanged(cancel)?;
    let reference = crate::process_runner::run_tool_binary(
        reference_decoder,
        &[
            "-limit".into(),
            "thread".into(),
            "1".into(),
            "-limit".into(),
            "memory".into(),
            "128MiB".into(),
            "-limit".into(),
            "map".into(),
            "256MiB".into(),
            "-limit".into(),
            "disk".into(),
            "0".into(),
            format!("JPEG:{source_text}").into(),
            "-colorspace".into(),
            "sRGB".into(),
            "-depth".into(),
            "8".into(),
            "RGB:-".into(),
        ],
        cancel,
        remaining()?,
        bytes,
    )
    .map_err(io::Error::other)?;
    if reference.len() != bytes {
        return Err(invalid(
            "Reference JPEG decoder returned an unexpected sample count",
        ));
    }
    snapshot.assert_unchanged(cancel)?;
    let (stage, verified) = crate::stage_cleanup::prepare(
        || crate::batch_staging::create_jxl(destination_dir, journal_dir),
        |stage| {
            encode_bounded(
                tools.encoder,
                vec![
                    source.as_os_str().into(),
                    "-".into(),
                    "--lossless_jpeg=0".into(),
                    "--distance=0".into(),
                    "--modular=1".into(),
                    format!("--effort={effort}").into(),
                    "--num_threads=1".into(),
                    "--container=1".into(),
                ],
                cancel,
                deadline,
                stage,
                output_limit,
            )?;
            let verified = stage.capture_after_encoding(cancel)?;
            let inspection = run(
                tools.inspector,
                vec!["-v".into(), stage.path().as_os_str().into()],
                cancel,
                deadline,
            )?;
            let declared = SourceInfo {
                width: info.width.into(),
                height: info.height.into(),
                orientation: info.orientation,
                frames: 1,
                depth: 8,
                has_alpha: false,
                alpha_proven_opaque: true,
                colorspace: "sRGB".into(),
                profiles: vec![],
                source_srgb_proven: true,
            };
            let verified_metadata =
                verify_original_eligibility(Some(&declared), Some(8), true, Some(&inspection));
            if !verified_metadata.verified {
                return Err(invalid(format!(
                    "JPEG output metadata verification failed: {}",
                    verified_metadata.reasons.join("; ")
                )));
            }
            let decoded = crate::process_runner::run_tool_binary(
                tools.decoder,
                &[
                    stage.path().as_os_str().into(),
                    "-".into(),
                    "--output_format=png".into(),
                    "--bits_per_sample=8".into(),
                    "--color_space=RGB_D65_SRG_Rel_SRG".into(),
                    "--num_threads=1".into(),
                ],
                cancel,
                remaining()?,
                16 * 1024 * 1024,
            )
            .map_err(io::Error::other)?;
            let samples = crate::bmp_verify::BmpRgb {
                width: info.width.into(),
                height: info.height.into(),
                pixels: reference,
            };
            crate::bmp_png_compare::compare_bytes(&samples, &decoded, cancel)?;
            verified.assert_unchanged(cancel)?;
            snapshot.assert_unchanged(cancel)?;
            Ok(verified)
        },
    )?;
    Ok(ConvertedStage {
        stage,
        verified,
        source_path: source.to_owned(),
        source_snapshot: snapshot,
    })
}

/// Private pixel-lossless 24-bit BMP path. An explicit sRGB assumption is
/// required. The independent BMP reader supplies RGB samples; an independent
/// decoder emits bounded PNG on stdout for exact comparison without an
/// externally replaceable decoded verification file.
pub fn convert_bmp_lossless(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    scratch_root: &Path,
    tools: Tools<'_>,
    explicit_srgb: bool,
    cancel: &AtomicBool,
    timeout: Duration,
    expected: &SourceIdentity,
) -> io::Result<ConvertedStage> {
    convert_bmp_lossless_with_limit(
        source,
        destination_dir,
        journal_dir,
        scratch_root,
        tools,
        explicit_srgb,
        cancel,
        timeout,
        expected,
        None,
    )
}
pub(crate) fn convert_bmp_lossless_with_limit(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    scratch_root: &Path,
    tools: Tools<'_>,
    explicit_srgb: bool,
    cancel: &AtomicBool,
    timeout: Duration,
    expected: &SourceIdentity,
    output_limit: Option<u64>,
) -> io::Result<ConvertedStage> {
    use std::fs;
    if !explicit_srgb
        || source
            .extension()
            .and_then(|v| v.to_str())
            .is_none_or(|v| !v.eq_ignore_ascii_case("bmp"))
        || !scratch_root.is_absolute()
    {
        return Err(invalid("BMP requires explicit sRGB and a supported source"));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "BMP conversion timed out"))
    };
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    if source_snapshot.identity != *expected {
        return Err(invalid("BMP source changed since acceptance"));
    }
    let bmp = crate::bmp_verify::read_bmp(source, cancel)?;
    if bmp.pixels.len() > 12 * 1024 * 1024 {
        return Err(invalid("BMP samples exceed verification budget"));
    }
    source_snapshot.assert_unchanged(cancel)?;
    let _root_guard = crate::output_commit::journal_io::LockedDirectory::open(scratch_root)?;
    let scratch = scratch_root.join(format!("jxl-bmp-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&scratch)?;
    let _scratch_guard = crate::output_commit::journal_io::LockedDirectory::open(&scratch)?;
    #[cfg(windows)]
    crate::batch_staging::track_directory(&scratch, &_scratch_guard)?;
    let intermediate = scratch.join("intermediate.png");
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, bmp.width, bmp.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut writer = encoder.write_header().map_err(io::Error::other)?;
        writer
            .write_image_data(&bmp.pixels)
            .map_err(io::Error::other)?;
    }
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(invalid("BMP intermediate exceeds budget"));
    }
    let intermediate_snapshot = write_intermediate_png(&intermediate, &bytes, cancel)?;
    crate::bmp_png_compare::compare(&bmp, &intermediate, cancel)?;

    let mut converted = convert_png_with_limit(
        &intermediate,
        destination_dir,
        journal_dir,
        Tools {
            encoder: tools.encoder,
            decoder: tools.decoder,
            inspector: tools.inspector,
        },
        cancel,
        remaining()?,
        Some(&intermediate_snapshot.identity),
        &PngEncoding::default(),
        output_limit,
    )?;
    let decoded = crate::process_runner::run_tool_binary(
        tools.decoder,
        &[
            converted.stage.path().as_os_str().into(),
            "-".into(),
            "--output_format=png".into(),
            "--bits_per_sample=8".into(),
            "--color_space=RGB_D65_SRG_Rel_SRG".into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining()?,
        16 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    crate::bmp_png_compare::compare_bytes(&bmp, &decoded, cancel)?;
    intermediate_snapshot.assert_unchanged(cancel)?;
    converted.verified.assert_unchanged(cancel)?;
    source_snapshot.assert_unchanged(cancel)?;
    converted.source_path = source.to_owned();
    converted.source_snapshot = source_snapshot;
    Ok(converted)
}

/// A WebP stage deliberately cannot be converted into an original-action receipt.
/// Publication and timestamp handling remain gated until a dedicated receipt exists.
#[cfg(windows)]
pub(crate) struct WebpConverted {
    _converted: ConvertedStage,
    pub(crate) lossy: bool,
    pub(crate) animated: bool,
}
#[cfg(windows)]
impl crate::near_comparison::Candidate for WebpConverted {
    fn bytes(&self) -> u64 { self._converted.output_bytes() }
    fn discard_candidate(self) -> io::Result<()> { self.into_converted().discard() }
}
#[cfg(windows)]
impl WebpConverted {
    pub(crate) async fn for_publication(self, cancel: &AtomicBool) -> io::Result<Self> {
        Ok(Self { _converted: self._converted.for_publication(cancel).await?, lossy: self.lossy, animated: self.animated })
    }
    pub(crate) fn into_converted(self) -> ConvertedStage {
        self._converted
    }
}

/// Narrow WebP conversion with independent RGB/RGBA and exact alpha verification.
/// The helper runs under a process memory cap and all source files remain intact.
#[cfg(windows)]
pub(crate) fn convert_webp(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    scratch_root: &Path,
    tools: Tools<'_>,
    helper: &Path,
    explicit_srgb: bool,
    cancel: &AtomicBool,
    timeout: Duration,
    expected: &SourceIdentity,
    output_limit: Option<u64>,
    encoding: &PngEncoding,
) -> io::Result<WebpConverted> {
    if !explicit_srgb || !scratch_root.is_absolute() {
        return Err(invalid(
            "WebP requires explicit sRGB and a valid scratch root",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "WebP conversion timed out"))
    };
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    if source_snapshot.identity != *expected {
        return Err(invalid("WebP source changed since acceptance"));
    }
    let source_pin = source_snapshot.pin_read_only(cancel)?;
    let rgb = match crate::webp_reference::read(source, helper, true, cancel) {
        Err(error) if error.kind() == io::ErrorKind::Unsupported
            && error.to_string() == "Animated WebP conversion is not yet supported" => {
                return webp_animation::convert(source, destination_dir, journal_dir, tools, helper,
                    cancel, remaining()?, expected, output_limit, encoding);
            }
        other => other?,
    };
    if rgb.pixels.len() > 48 * 1024 * 1024 {
        return Err(invalid("WebP samples exceed verification budget"));
    }
    let mut scratch = crate::restricted_scratch::RestrictedScratch::create(scratch_root)?;
    let intermediate = scratch.path.join("intermediate.png");
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, rgb.width, rgb.height);
        encoder.set_color(if rgb.alpha {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        });
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .write_header()
            .map_err(io::Error::other)?
            .write_image_data(&rgb.pixels)
            .map_err(io::Error::other)?;
    }
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(invalid("WebP intermediate exceeds budget"));
    }
    let intermediate_snapshot = write_intermediate_png(&intermediate, &bytes, cancel)?;

    let intermediate_pin = intermediate_snapshot.pin_read_only(cancel)?;
    crate::png_samples::compare(&intermediate, &bytes, true, cancel)?;
    let mut converted = convert_png_with_limit(
        &intermediate,
        destination_dir,
        journal_dir,
        Tools {
            encoder: tools.encoder,
            decoder: tools.decoder,
            inspector: tools.inspector,
        },
        cancel,
        remaining()?,
        Some(&intermediate_snapshot.identity),
        encoding,
        output_limit,
    )?;
    let stage_snapshot = SourceSnapshot::capture(converted.stage.path(), cancel)?;
    if &stage_snapshot.identity != converted.verified.identity() {
        return Err(invalid("WebP output stage changed"));
    }
    let stage_pin = stage_snapshot.pin_read_only(cancel)?;
    let decoded = crate::process_runner::run_png_verification_binary(
        tools.decoder,
        &[
            converted.stage.path().as_os_str().into(),
            "-".into(),
            "--output_format=png".into(),
            "--bits_per_sample=8".into(),
            "--color_space=RGB_D65_SRG_Rel_SRG".into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining()?,
        56 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    crate::png_samples::compare(
        &intermediate,
        &decoded,
        encoding.encoder().distance == 0.0,
        cancel,
    )?;
    stage_pin.assert_unchanged(cancel)?;
    intermediate_pin.assert_unchanged(cancel)?;
    source_pin.assert_unchanged(cancel)?;
    scratch.register(&intermediate, &intermediate_snapshot.identity)?;
    scratch.seal()?;
    converted.source_path = source.to_owned();
    converted.source_snapshot = source_snapshot;
    drop(intermediate_pin);
    drop(intermediate_snapshot);
    scratch.cleanup(&[
        converted.source_snapshot.identity.clone(),
        converted.verified.identity().clone(),
    ])?;
    Ok(WebpConverted {
        _converted: converted,
        lossy: encoding.encoder().distance != 0.0,
        animated: false,
    })
}

/// TGA evidence cannot authorize any original-file action.
#[cfg(windows)]
pub(crate) struct TgaConverted {
    _converted: ConvertedStage,
    pub(crate) lossy: bool,
}
#[cfg(windows)]
impl crate::near_comparison::Candidate for TgaConverted {
    fn bytes(&self) -> u64 { self._converted.output_bytes() }
    fn discard_candidate(self) -> io::Result<()> { self.into_converted().discard() }
}
#[cfg(windows)]
impl TgaConverted {
    pub(crate) async fn for_publication(self, cancel: &AtomicBool) -> io::Result<Self> {
        Ok(Self { _converted: self._converted.for_publication(cancel).await?, lossy: self.lossy })
    }
    pub(crate) fn into_converted(self) -> ConvertedStage {
        self._converted
    }
}

/// Narrow TGA conversion with independent RGB/RGBA and exact alpha verification.
/// The helper runs under a process memory cap and all source files remain intact.
#[cfg(windows)]
pub(crate) fn convert_tga(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    scratch_root: &Path,
    tools: Tools<'_>,
    explicit_srgb: bool,
    cancel: &AtomicBool,
    timeout: Duration,
    expected: &SourceIdentity,
    output_limit: Option<u64>,
    encoding: &PngEncoding,
) -> io::Result<TgaConverted> {
    if !explicit_srgb || !scratch_root.is_absolute() {
        return Err(invalid(
            "TGA requires explicit sRGB and a valid scratch root",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "TGA conversion timed out"))
    };
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    if source_snapshot.identity != *expected {
        return Err(invalid("TGA source changed since acceptance"));
    }
    let source_pin = source_snapshot.pin_read_only(cancel)?;
    let rgb = crate::tga_reference::read(source, cancel)?;
    if rgb.pixels.len() > 12 * 1024 * 1024 {
        return Err(invalid("TGA samples exceed verification budget"));
    }
    let mut scratch = crate::restricted_scratch::RestrictedScratch::create(scratch_root)?;
    let intermediate = scratch.path.join("intermediate.png");
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, rgb.width, rgb.height);
        encoder.set_color(if rgb.alpha {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        });
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .write_header()
            .map_err(io::Error::other)?
            .write_image_data(&rgb.pixels)
            .map_err(io::Error::other)?;
    }
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(invalid("TGA intermediate exceeds budget"));
    }
    let intermediate_snapshot = write_intermediate_png(&intermediate, &bytes, cancel)?;

    let intermediate_pin = intermediate_snapshot.pin_read_only(cancel)?;
    crate::png_samples::compare(&intermediate, &bytes, true, cancel)?;
    let mut converted = convert_png_with_limit(
        &intermediate,
        destination_dir,
        journal_dir,
        Tools {
            encoder: tools.encoder,
            decoder: tools.decoder,
            inspector: tools.inspector,
        },
        cancel,
        remaining()?,
        Some(&intermediate_snapshot.identity),
        encoding,
        output_limit,
    )?;
    let stage_snapshot = SourceSnapshot::capture(converted.stage.path(), cancel)?;
    if &stage_snapshot.identity != converted.verified.identity() {
        return Err(invalid("TGA output stage changed"));
    }
    let stage_pin = stage_snapshot.pin_read_only(cancel)?;
    let decoded = crate::process_runner::run_tool_binary(
        tools.decoder,
        &[
            converted.stage.path().as_os_str().into(),
            "-".into(),
            "--output_format=png".into(),
            "--bits_per_sample=8".into(),
            "--color_space=RGB_D65_SRG_Rel_SRG".into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining()?,
        16 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    crate::png_samples::compare(
        &intermediate,
        &decoded,
        encoding.encoder().distance == 0.0,
        cancel,
    )?;
    stage_pin.assert_unchanged(cancel)?;
    intermediate_pin.assert_unchanged(cancel)?;
    source_pin.assert_unchanged(cancel)?;
    scratch.register(&intermediate, &intermediate_snapshot.identity)?;
    scratch.seal()?;
    converted.source_path = source.to_owned();
    converted.source_snapshot = source_snapshot;
    drop(intermediate_pin);
    drop(intermediate_snapshot);
    scratch.cleanup(&[
        converted.source_snapshot.identity.clone(),
        converted.verified.identity().clone(),
    ])?;
    Ok(TgaConverted {
        _converted: converted,
        lossy: encoding.encoder().distance != 0.0,
    })
}

/// BMP evidence cannot authorize any original-file action.
#[cfg(windows)]
pub(crate) struct BmpPixelConverted {
    _converted: ConvertedStage,
    pub(crate) lossy: bool,
}
#[cfg(windows)]
impl crate::near_comparison::Candidate for BmpPixelConverted {
    fn bytes(&self) -> u64 { self._converted.output_bytes() }
    fn discard_candidate(self) -> io::Result<()> { self.into_converted().discard() }
}
#[cfg(windows)]
impl BmpPixelConverted {
    pub(crate) async fn for_publication(self, cancel: &AtomicBool) -> io::Result<Self> {
        Ok(Self { _converted: self._converted.for_publication(cancel).await?, lossy: self.lossy })
    }
    pub(crate) fn into_converted(self) -> ConvertedStage {
        self._converted
    }
}

/// Narrow BMP conversion with independent RGB/RGBA and exact alpha verification.
/// The helper runs under a process memory cap and all source files remain intact.
#[cfg(windows)]
pub(crate) fn convert_bmp_pixel(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    scratch_root: &Path,
    tools: Tools<'_>,
    explicit_srgb: bool,
    cancel: &AtomicBool,
    timeout: Duration,
    expected: &SourceIdentity,
    output_limit: Option<u64>,
    encoding: &PngEncoding,
) -> io::Result<BmpPixelConverted> {
    if !explicit_srgb || !scratch_root.is_absolute() {
        return Err(invalid(
            "BMP requires explicit sRGB and a valid scratch root",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "BMP conversion timed out"))
    };
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    if source_snapshot.identity != *expected {
        return Err(invalid("BMP source changed since acceptance"));
    }
    let source_pin = source_snapshot.pin_read_only(cancel)?;
    let rgb = crate::bmp_verify::read_bmp(source, cancel)?;
    if rgb.pixels.len() > 12 * 1024 * 1024 {
        return Err(invalid("BMP samples exceed verification budget"));
    }
    let mut scratch = crate::restricted_scratch::RestrictedScratch::create(scratch_root)?;
    let intermediate = scratch.path.join("intermediate.png");
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, rgb.width, rgb.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .write_header()
            .map_err(io::Error::other)?
            .write_image_data(&rgb.pixels)
            .map_err(io::Error::other)?;
    }
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(invalid("BMP intermediate exceeds budget"));
    }
    let intermediate_snapshot = write_intermediate_png(&intermediate, &bytes, cancel)?;

    let intermediate_pin = intermediate_snapshot.pin_read_only(cancel)?;
    crate::png_samples::compare(&intermediate, &bytes, true, cancel)?;
    let mut converted = convert_png_with_limit(
        &intermediate,
        destination_dir,
        journal_dir,
        Tools {
            encoder: tools.encoder,
            decoder: tools.decoder,
            inspector: tools.inspector,
        },
        cancel,
        remaining()?,
        Some(&intermediate_snapshot.identity),
        encoding,
        output_limit,
    )?;
    let stage_snapshot = SourceSnapshot::capture(converted.stage.path(), cancel)?;
    if &stage_snapshot.identity != converted.verified.identity() {
        return Err(invalid("BMP output stage changed"));
    }
    let stage_pin = stage_snapshot.pin_read_only(cancel)?;
    let decoded = crate::process_runner::run_tool_binary(
        tools.decoder,
        &[
            converted.stage.path().as_os_str().into(),
            "-".into(),
            "--output_format=png".into(),
            "--bits_per_sample=8".into(),
            "--color_space=RGB_D65_SRG_Rel_SRG".into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining()?,
        16 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    crate::png_samples::compare(
        &intermediate,
        &decoded,
        encoding.encoder().distance == 0.0,
        cancel,
    )?;
    stage_pin.assert_unchanged(cancel)?;
    intermediate_pin.assert_unchanged(cancel)?;
    source_pin.assert_unchanged(cancel)?;
    scratch.register(&intermediate, &intermediate_snapshot.identity)?;
    scratch.seal()?;
    converted.source_path = source.to_owned();
    converted.source_snapshot = source_snapshot;
    drop(intermediate_pin);
    drop(intermediate_snapshot);
    scratch.cleanup(&[
        converted.source_snapshot.identity.clone(),
        converted.verified.identity().clone(),
    ])?;
    Ok(BmpPixelConverted {
        _converted: converted,
        lossy: encoding.encoder().distance != 0.0,
    })
}

/// GIF evidence cannot authorize any original-file action.
#[cfg(windows)]
pub(crate) struct GifConverted {
    _converted: ConvertedStage,
    pub(crate) lossy: bool,
    pub(crate) animated: bool,
}
#[cfg(windows)]
impl crate::near_comparison::Candidate for GifConverted {
    fn bytes(&self) -> u64 { self._converted.output_bytes() }
    fn discard_candidate(self) -> io::Result<()> { self.into_converted().discard() }
}
#[cfg(windows)]
impl GifConverted {
    pub(crate) async fn for_publication(self, cancel: &AtomicBool) -> io::Result<Self> {
        Ok(Self { _converted: self._converted.for_publication(cancel).await?, lossy: self.lossy, animated: self.animated })
    }
    pub(crate) fn into_converted(self) -> ConvertedStage {
        self._converted
    }
}

/// Narrow GIF conversion with independent RGB/RGBA and exact alpha verification.
/// The helper runs under a process memory cap and all source files remain intact.
#[cfg(windows)]
pub(crate) fn convert_gif(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    scratch_root: &Path,
    tools: Tools<'_>,
    explicit_srgb: bool,
    cancel: &AtomicBool,
    timeout: Duration,
    expected: &SourceIdentity,
    output_limit: Option<u64>,
    encoding: &PngEncoding,
) -> io::Result<GifConverted> {
    if !explicit_srgb || !scratch_root.is_absolute() {
        return Err(invalid(
            "GIF requires explicit sRGB and a valid scratch root",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "GIF conversion timed out"))
    };
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    if source_snapshot.identity != *expected {
        return Err(invalid("GIF source changed since acceptance"));
    }
    let source_pin = source_snapshot.pin_read_only(cancel)?;
    let rgb = match crate::gif_reference::read(source, cancel) {
        Ok(rgb) => rgb,
        Err(error) if error.kind() == io::ErrorKind::Unsupported => {
            return gif_animation::convert(source, destination_dir, journal_dir, tools, cancel,
                timeout, expected, output_limit, encoding);
        }
        Err(error) => return Err(error),
    };
    if rgb.pixels.len() > 12 * 1024 * 1024 {
        return Err(invalid("GIF samples exceed verification budget"));
    }
    let mut scratch = crate::restricted_scratch::RestrictedScratch::create(scratch_root)?;
    let intermediate = scratch.path.join("intermediate.png");
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, rgb.width, rgb.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .write_header()
            .map_err(io::Error::other)?
            .write_image_data(&rgb.pixels)
            .map_err(io::Error::other)?;
    }
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(invalid("GIF intermediate exceeds budget"));
    }
    let intermediate_snapshot = write_intermediate_png(&intermediate, &bytes, cancel)?;

    let intermediate_pin = intermediate_snapshot.pin_read_only(cancel)?;
    crate::png_samples::compare(&intermediate, &bytes, true, cancel)?;
    let mut converted = convert_png_with_limit(
        &intermediate,
        destination_dir,
        journal_dir,
        Tools {
            encoder: tools.encoder,
            decoder: tools.decoder,
            inspector: tools.inspector,
        },
        cancel,
        remaining()?,
        Some(&intermediate_snapshot.identity),
        encoding,
        output_limit,
    )?;
    let stage_snapshot = SourceSnapshot::capture(converted.stage.path(), cancel)?;
    if &stage_snapshot.identity != converted.verified.identity() {
        return Err(invalid("GIF output stage changed"));
    }
    let stage_pin = stage_snapshot.pin_read_only(cancel)?;
    let decoded = crate::process_runner::run_tool_binary(
        tools.decoder,
        &[
            converted.stage.path().as_os_str().into(),
            "-".into(),
            "--output_format=png".into(),
            "--bits_per_sample=8".into(),
            "--color_space=RGB_D65_SRG_Rel_SRG".into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining()?,
        16 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    crate::png_samples::compare(
        &intermediate,
        &decoded,
        encoding.encoder().distance == 0.0,
        cancel,
    )?;
    stage_pin.assert_unchanged(cancel)?;
    intermediate_pin.assert_unchanged(cancel)?;
    source_pin.assert_unchanged(cancel)?;
    scratch.register(&intermediate, &intermediate_snapshot.identity)?;
    scratch.seal()?;
    converted.source_path = source.to_owned();
    converted.source_snapshot = source_snapshot;
    drop(intermediate_pin);
    drop(intermediate_snapshot);
    scratch.cleanup(&[
        converted.source_snapshot.identity.clone(),
        converted.verified.identity().clone(),
    ])?;
    Ok(GifConverted {
        _converted: converted,
        lossy: encoding.encoder().distance != 0.0,
        animated: false,
    })
}

/// HEIC output capability cannot authorize an original-file action.
#[cfg(windows)]
pub(crate) struct HeicConverted {
    _converted: ConvertedStage,
    pub(crate) lossy: bool,
}
#[cfg(windows)]
impl crate::near_comparison::Candidate for HeicConverted {
    fn bytes(&self) -> u64 { self._converted.output_bytes() }
    fn discard_candidate(self) -> io::Result<()> { self.into_converted().discard() }
}
#[cfg(windows)]
impl HeicConverted {
    pub(crate) async fn for_publication(self, cancel: &AtomicBool) -> io::Result<Self> {
        Ok(Self { _converted: self._converted.for_publication(cancel).await?, lossy: self.lossy })
    }
    pub(crate) fn into_converted(self) -> ConvertedStage {
        self._converted
    }
}
#[cfg(windows)]
pub(crate) fn convert_heic(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    scratch_root: &Path,
    tools: Tools<'_>,
    helper: &Path,
    magick: &Path,
    explicit_srgb: bool,
    cancel: &AtomicBool,
    timeout: Duration,
    expected: &SourceIdentity,
    output_limit: Option<u64>,
    encoding: &PngEncoding,
) -> io::Result<HeicConverted> {
    if !explicit_srgb || !scratch_root.is_absolute() {
        return Err(invalid(
            "HEIC requires explicit sRGB and a valid scratch root",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "HEIC conversion timed out"))
    };
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    if source_snapshot.identity != *expected {
        return Err(invalid("HEIC source changed since acceptance"));
    }
    let source_pin = source_snapshot.pin_read_only(cancel)?;
    let rgb = crate::heic_reference::read(source, helper, magick, true, cancel)?;
    if rgb.pixels.len() > 12 * 1024 * 1024 {
        return Err(invalid("HEIC samples exceed verification budget"));
    }
    let mut scratch = crate::restricted_scratch::RestrictedScratch::create(scratch_root)?;
    let intermediate = scratch.path.join("intermediate.png");
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, rgb.width, rgb.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .write_header()
            .map_err(io::Error::other)?
            .write_image_data(&rgb.pixels)
            .map_err(io::Error::other)?;
    }
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(invalid("HEIC intermediate exceeds budget"));
    }
    let intermediate_snapshot = write_intermediate_png(&intermediate, &bytes, cancel)?;

    let intermediate_pin = intermediate_snapshot.pin_read_only(cancel)?;
    crate::png_samples::compare(&intermediate, &bytes, true, cancel)?;
    let mut converted = convert_png_with_limit(
        &intermediate,
        destination_dir,
        journal_dir,
        Tools {
            encoder: tools.encoder,
            decoder: tools.decoder,
            inspector: tools.inspector,
        },
        cancel,
        remaining()?,
        Some(&intermediate_snapshot.identity),
        encoding,
        output_limit,
    )?;
    let stage_snapshot = SourceSnapshot::capture(converted.stage.path(), cancel)?;
    if &stage_snapshot.identity != converted.verified.identity() {
        return Err(invalid("HEIC output stage changed"));
    }
    let stage_pin = stage_snapshot.pin_read_only(cancel)?;
    let decoded = crate::process_runner::run_tool_binary(
        tools.decoder,
        &[
            converted.stage.path().as_os_str().into(),
            "-".into(),
            "--output_format=png".into(),
            "--bits_per_sample=8".into(),
            "--color_space=RGB_D65_SRG_Rel_SRG".into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining()?,
        16 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    crate::png_samples::compare(
        &intermediate,
        &decoded,
        encoding.encoder().distance == 0.0,
        cancel,
    )?;
    stage_pin.assert_unchanged(cancel)?;
    intermediate_pin.assert_unchanged(cancel)?;
    source_pin.assert_unchanged(cancel)?;
    scratch.register(&intermediate, &intermediate_snapshot.identity)?;
    scratch.seal()?;
    converted.source_path = source.to_owned();
    converted.source_snapshot = source_snapshot;
    drop(intermediate_pin);
    drop(intermediate_snapshot);
    scratch.cleanup(&[
        converted.source_snapshot.identity.clone(),
        converted.verified.identity().clone(),
    ])?;
    Ok(HeicConverted {
        _converted: converted,
        lossy: encoding.encoder().distance != 0.0,
    })
}

pub struct Tools<'a> {
    pub encoder: &'a Path,
    pub decoder: &'a Path,
    pub inspector: &'a Path,
}

#[derive(Clone, Debug)]
pub struct PngEncoding {
    encoder: EncoderSettings,
    threads: i32,
    assume_untagged_srgb: bool,
}
impl PngEncoding {
    fn sample_comparison(&self, source_depth: u8) -> crate::png_samples::Comparison {
        crate::png_samples::Comparison {
            exact_color: self.encoder.distance == 0.0
                && self.encoder.output_bit_depth.resolve(source_depth) >= source_depth,
            exact_alpha: self.encoder.alpha_distance == 0.0,
            keep_invisible: self.encoder.keep_invisible,
        }
    }

    pub fn new(encoder: EncoderSettings, threads: i32) -> io::Result<Self> {
        let supported_depth = matches!(
            encoder.output_bit_depth,
            OutputBitDepth::Auto | OutputBitDepth::Bits(8 | 10 | 12 | 16)
        );
        if !supported_depth
            || !(0..=64).contains(&threads)
            || !(1..=11).contains(&encoder.effort)
            || !encoder.distance.is_finite()
            || !(0.0..=25.0).contains(&encoder.distance)
            || !matches!(encoder.math_mode.as_str(), "modular" | "vardct")
            || !(0.0..=25.0).contains(&encoder.alpha_distance)
            || encoder.faster_decoding > 4
            || !matches!(encoder.group_order.as_str(), "auto" | "scanline" | "center")
            || !matches!(encoder.buffering.as_str(), "auto" | "full" | "streaming")
            || (encoder.noise && (encoder.math_mode != "vardct" || encoder.distance <= 0.0
                || !encoder.noise_iso.is_finite() || encoder.noise_iso <= 0.0 || encoder.noise_iso > 100000.0))
        {
            return Err(invalid("Unsupported PNG encoding option"));
        }
        Ok(Self {
            encoder,
            threads,
            assume_untagged_srgb: false,
        })
    }
    pub fn with_untagged_srgb(mut self, assume: bool) -> Self {
        self.assume_untagged_srgb = assume;
        self
    }
    pub(crate) fn with_threads(&self, threads: i32) -> Self {
        Self { threads, ..self.clone() }
    }
    pub fn assumes_untagged_srgb(&self) -> bool {
        self.assume_untagged_srgb
    }
    pub fn encoder(&self) -> &EncoderSettings {
        &self.encoder
    }
    pub fn threads(&self) -> i32 {
        self.threads
    }
}
impl Default for PngEncoding {
    fn default() -> Self {
        Self::new(
            EncoderSettings {
                output_bit_depth: OutputBitDepth::Auto,
                force_vardct: false,
                effort: 3,
                faster_decoding: 0,
                alpha_distance: 0.0,
                keep_invisible: true,
                progressive: false,
                group_order: "auto".into(),
                buffering: "auto".into(),
                distance: 0.0,
                math_mode: "modular".into(),
                noise: false,
                noise_iso: 10.0,
            },
            1,
        )
        .expect("valid default encoding")
    }
}

/// The output is still an app-owned temporary and must not be published solely
/// because this function returned successfully.
pub struct ConvertedStage {
    stage: StagedOutput,
    verified: VerifiedStage,
    source_path: std::path::PathBuf,
    source_snapshot: SourceSnapshot,
}
impl ConvertedStage {
    pub(crate) fn output_bytes(&self) -> u64 {
        self.verified.identity().size
    }
    pub(crate) fn discard(self) -> io::Result<()> {
        let Self { stage, verified, source_path: _, source_snapshot } = self;
        let identity = verified.identity().clone();
        stage.remember_verified(&identity);
        drop((verified, source_snapshot));
        crate::iff_preview_cleanup::candidate(&stage, &identity)
    }
    pub(crate) async fn for_publication(self, cancel: &AtomicBool) -> io::Result<Self> {
        let Self { stage, verified, source_path, source_snapshot } = self;
        let (stage, verified, source_snapshot) = crate::publication_phase::Detached::new(stage, verified, source_snapshot).resume(cancel).await?;
        Ok(Self { stage, verified, source_path, source_snapshot })
    }

    pub(crate) fn into_parts(
        self,
    ) -> (
        StagedOutput,
        VerifiedStage,
        std::path::PathBuf,
        SourceSnapshot,
    ) {
        (
            self.stage,
            self.verified,
            self.source_path,
            self.source_snapshot,
        )
    }
    #[cfg(test)]
    pub(crate) fn fixture(
        stage: StagedOutput,
        verified: VerifiedStage,
        source_path: std::path::PathBuf,
        source_snapshot: SourceSnapshot,
    ) -> Self {
        Self {
            stage,
            verified,
            source_path,
            source_snapshot,
        }
    }
    #[cfg(test)]
    pub(crate) fn stage(&self) -> &StagedOutput {
        &self.stage
    }
}

/// A JPEG capability can only be produced after an independent decoder
/// reconstructs exactly the original bytes and all identities are rechecked.
pub fn convert_jpeg_lossless(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    encoder: &Path,
    decoder: &Path,
    cancelled: &AtomicBool,
    timeout: Duration,
    expected: &SourceIdentity,
) -> io::Result<ConvertedStage> {
    convert_jpeg_lossless_with_limit(
        source,
        destination_dir,
        journal_dir,
        encoder,
        decoder,
        cancelled,
        timeout,
        expected,
        None,
    )
}
pub(crate) fn convert_jpeg_lossless_with_limit(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    encoder: &Path,
    decoder: &Path,
    cancelled: &AtomicBool,
    timeout: Duration,
    expected: &SourceIdentity,
    output_limit: Option<u64>,
) -> io::Result<ConvertedStage> {
    if !source.is_absolute() || !matches!(crate::image_signature::extension(source)?.as_str(), "jpg" | "jpeg" | "jpe" | "jfif") {
        return Err(invalid("Expected an absolute JPEG source path"));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid timeout"))?;
    let snapshot = SourceSnapshot::capture(source, cancelled)?;
    if snapshot.identity != *expected {
        return Err(invalid("Source changed since batch acceptance"));
    }
    let (stage, verified) = crate::stage_cleanup::prepare(
        || crate::batch_staging::create_jxl(destination_dir, journal_dir),
        |stage| {
            encode_bounded(
                encoder,
                vec![
                    source.as_os_str().into(),
                    "-".into(),
                    "--lossless_jpeg=1".into(),
                    "--effort=7".into(),
                    "--num_threads=1".into(),
                    "--container=1".into(),
                ],
                cancelled,
                deadline,
                stage,
                output_limit,
            )?;
            let verified = stage.capture_after_encoding(cancelled)?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Conversion deadline expired",
                ));
            }
            if !crate::jpeg_reconstruction::verify(
                stage.path(),
                decoder,
                &snapshot.identity,
                cancelled,
                remaining,
            )? {
                return Err(invalid("JPEG reconstruction differs from source"));
            }
            verified.assert_unchanged(cancelled)?;
            snapshot.assert_unchanged(cancelled)?;
            Ok(verified)
        },
    )?;
    Ok(ConvertedStage {
        stage,
        verified,
        source_path: source.to_owned(),
        source_snapshot: snapshot,
    })
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Accept static sRGB PNGs and safely framed text/resolution metadata.
/// Other color profiles and unsupported image layouts remain rejected.
#[derive(Default)]
pub(crate) struct PngNotes {
    pub assumed: bool,
    pub gamma_045: bool,
    pub trailing: bool,
}

#[cfg(test)]
fn inspect_png(path: &Path, assume_untagged: bool) -> io::Result<(SourceInfo, bool)> {
    inspect_png_bounded(path, assume_untagged, MAX_SOURCE_BYTES).map(|(info, notes)| (info, notes.assumed))
}

fn inspect_png_bounded(path: &Path, assume_untagged: bool, limit: u64) -> io::Result<(SourceInfo, PngNotes)> {
    let mut data = Vec::new();
    File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(invalid("PNG exceeds the experimental size limit"));
    }
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(invalid("Not a PNG file"));
    }
    let mut offset = 8usize;
    let (mut dimensions, mut srgb, mut data_started, mut data_ended, mut end) =
        (None, false, false, false, false);
    let (mut indexed, mut palette_entries, mut transparency, mut physical) = (false, None, false, false);
    let (mut gamma, mut chromaticity, mut icc, mut background, mut timestamp) = (false, false, false, false, false);
    let mut metadata = png_metadata::Ancillary::default();
    let mut notes = PngNotes::default();
    while offset < data.len() {
        if data.len() - offset < 12 {
            return Err(invalid("Truncated PNG chunk"));
        }
        let length = u32::from_be_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        let chunk_end = offset
            .checked_add(12)
            .and_then(|n| n.checked_add(length))
            .filter(|n| *n <= data.len())
            .ok_or_else(|| invalid("Invalid PNG chunk length"))?;
        let name = &data[offset + 4..offset + 8];
        let body = &data[offset + 8..offset + 8 + length];
        if !png_metadata::valid_crc(&data[offset..chunk_end]) {
            return Err(invalid("Invalid PNG chunk checksum"));
        }
        match name {
            b"IHDR" if offset == 8 && dimensions.is_none() && body.len() == 13 => {
                let width = u32::from_be_bytes(body[..4].try_into().unwrap());
                let height = u32::from_be_bytes(body[4..8].try_into().unwrap());
                let color = body[9];
                let source_depth = body[8];
                indexed = color == 3;
                let supported_depth = if indexed {
                    matches!(source_depth, 1 | 2 | 4 | 8)
                } else {
                    matches!(source_depth, 8 | 16)
                };
                if width == 0
                    || height == 0
                    || !supported_depth
                    || !matches!(color, 0 | 2 | 3 | 4 | 6)
                    || body[10..12] != [0, 0]
                    || body[12] > 1
                    || (indexed && body[12] != 0)
                {
                    return Err(invalid(
                        "Only static supported sRGB PNG formats are accepted",
                    ));
                }
                dimensions = Some((
                    width,
                    height,
                    if indexed { 8 } else { source_depth },
                    matches!(color, 4 | 6),
                    matches!(color, 0 | 4),
                    source_depth,
                ));
            }
            b"caBX" | b"eXIf" | b"sBIT" | b"oFFs" if dimensions.is_some() => {
                metadata.accept(&data[offset..chunk_end], data[25], data[24], data_started, palette_entries.is_some())?;
                if data_started { data_ended = true; }
            }
            b"sRGB"
                if dimensions.is_some()
                    && !srgb
                    && !icc
                    && !data_started
                    && palette_entries.is_none()
                    && body.len() == 1
                    && body[0] <= 3 =>
            {
                srgb = true
            }
            b"gAMA"
                if dimensions.is_some()
                    && !gamma
                    && !data_started
                    && palette_entries.is_none()
                    && (body == 45455u32.to_be_bytes() || body == 45000u32.to_be_bytes()) =>
            {
                gamma = true;
                notes.gamma_045 = body == 45000u32.to_be_bytes();
            }
            b"gAMA" if body.len() == 4 && body != 45455u32.to_be_bytes() => {
                return Err(invalid("Unsupported PNG gamma"));
            }
            b"iCCP" if dimensions.is_some() && !icc && !srgb && !data_started && palette_entries.is_none() => {
                let end = body.iter().position(|b| *b == 0).filter(|end| (1..=79).contains(end))
                    .ok_or_else(|| invalid("Invalid PNG color profile"))?;
                if body.get(end + 1) != Some(&0) { return Err(invalid("Invalid PNG color profile")); }
                let mut profile = Vec::new();
                flate2::read::ZlibDecoder::new(&body[end + 2..]).take(3145).read_to_end(&mut profile)
                    .map_err(|_| invalid("Invalid PNG color profile"))?;
                if !crate::srgb_profile::is_windows_srgb(&profile) && !png_metadata::compact_urgb(&profile, data[25], data[24]) {
                    return Err(invalid("Unsupported PNG color profile"));
                }
                icc = true;
                srgb = true;
            }
            b"cHRM" if dimensions.is_some() && !chromaticity && !data_started && palette_entries.is_none() && body.len() == 32 => {
                let standard = [31270u32, 32900, 64000, 33000, 30000, 60000, 15000, 6000];
                if body.chunks_exact(4).zip(standard).any(|(v, expected)| u32::from_be_bytes(v.try_into().unwrap()).abs_diff(expected) > 2) {
                    return Err(invalid("Unsupported PNG chromaticities"));
                }
                chromaticity = true;
            }
            b"PLTE"
                if indexed
                    && (srgb || assume_untagged)
                    && !data_started
                    && palette_entries.is_none()
                    && !body.is_empty()
                    && body.len() % 3 == 0
                    && body.len() / 3 <= (1usize << dimensions.unwrap().5) =>
            {
                palette_entries = Some(body.len() / 3);
            }
            b"tRNS"
                if indexed
                    && !data_started
                    && !transparency
                    && palette_entries.is_some_and(|n| !body.is_empty() && body.len() <= n) =>
            {
                transparency = true;
            }
            b"pHYs" if dimensions.is_some() && !physical && !data_started && body.len() == 9 && body[8] <= 1 => {
                physical = true;
            }
            b"bKGD" if dimensions.is_some() && !background && !data_started => {
                let (_, _, _, _, gray, source_depth) = dimensions.unwrap();
                let max = (1u32 << source_depth) - 1;
                let valid = if indexed {
                    body.len() == 1 && palette_entries.is_some_and(|n| usize::from(body[0]) < n)
                } else if gray {
                    body.len() == 2 && u32::from(u16::from_be_bytes([body[0], body[1]])) <= max
                } else {
                    body.len() == 6 && body.chunks_exact(2).all(|v| u32::from(u16::from_be_bytes([v[0], v[1]])) <= max)
                };
                if !valid { return Err(invalid("Invalid PNG background metadata")); }
                background = true;
            }
            b"tIME" if dimensions.is_some() && !timestamp && body.len() == 7 => {
                let year = u16::from_be_bytes([body[0], body[1]]);
                if year == 0 || !(1..=12).contains(&body[2]) || !(1..=31).contains(&body[3])
                    || body[4] > 23 || body[5] > 59 || body[6] > 60 {
                    return Err(invalid("Invalid PNG modification time"));
                }
                if data_started { data_ended = true; }
                timestamp = true;
            }
            b"tEXt" | b"zTXt" | b"iTXt" if dimensions.is_some() && valid_png_text(name, body) => {
                if data_started { data_ended = true; }
            }
            b"IDAT"
                if dimensions.is_some()
                    && (srgb || assume_untagged)
                    && !data_ended
                    && (!indexed || palette_entries.is_some()) =>
            {
                data_started = true
            }
            b"IEND" if data_started && !end && body.is_empty() => {
                if chunk_end != data.len() {
                    if &data[chunk_end..] != png_metadata::IEND && !png_metadata::stale_image_tail(&data[chunk_end..]) {
                        return Err(invalid("PNG contains trailing data after IEND"));
                    }
                    notes.trailing = true;
                    end = true;
                    data_ended = true;
                    break;
                }
                data_ended = true;
                end = true;
            }
            _ => {
                return Err(invalid(
                    "PNG has unsupported, duplicate or misplaced metadata",
                ))
            }
        }
        offset = chunk_end;
    }
    if !end || !data_ended {
        return Err(invalid("PNG is incomplete"));
    }
    let (width, height, depth, alpha_channel, gray, _) =
        dimensions.ok_or_else(|| invalid("PNG dimensions missing"))?;
    let has_alpha = alpha_channel || transparency;
    if notes.gamma_045 && (srgb || gray || indexed || chromaticity) {
        return Err(invalid("Unsupported or conflicting PNG gamma metadata"));
    }
    notes.assumed = !srgb;
    Ok((
        SourceInfo {
            width,
            height,
            orientation: 1,
            frames: 1,
            depth,
            has_alpha,
            alpha_proven_opaque: !has_alpha,
            colorspace: if notes.gamma_045 { "RGB-gamma-0.45" } else if gray { "sRGB-gray" } else { "sRGB" }.into(),
            profiles: vec![],
            source_srgb_proven: !notes.gamma_045,
        },
        notes,
    ))
}

// Normalize recognized sRGB chunks only in the encoder input. An explicit
// 0.45 transfer is preserved and verified separately. The original remains
// unchanged and is independently decoded for sample verification.
fn normalize_png_color_chunks(source: &Path, limit: u64, assumed: bool) -> io::Result<Option<Vec<u8>>> {
    let mut data = Vec::new();
    File::open(source)?.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit || !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(invalid("Invalid or oversized PNG"));
    }
    let mut offset = 8usize;
    let mut changed = false;
    let mut kept_exif = false;
    while offset + 12 <= data.len() {
        let len = u32::from_be_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        let end = offset.checked_add(12).and_then(|v| v.checked_add(len))
            .filter(|v| *v <= data.len()).ok_or_else(|| invalid("Invalid PNG chunk length"))?;
        if &data[offset..end] == png_metadata::IEND && end < data.len() {
            if &data[end..] != png_metadata::IEND && !png_metadata::stale_image_tail(&data[end..]) { return Err(invalid("Invalid PNG tail")); }
            data.truncate(end);
            changed = true;
            break;
        }
        let kind = &data[offset + 4..offset + 8];
        // Inspection allowed only upright EXIF and at most one identical repeat.
        let duplicate_exif = kind == b"eXIf" && std::mem::replace(&mut kept_exif, true);
        if duplicate_exif || matches!(kind, b"iCCP" | b"cHRM" | b"caBX" | b"sBIT" | b"oFFs")
            || (assumed && &data[offset + 4..offset + 8] == b"gAMA" && data[offset + 8..end - 4] == 45455u32.to_be_bytes()) {
            data.drain(offset..end);
            changed = true;
            continue;
        }
        offset = end;
    }
    Ok(changed.then_some(data))
}

/// Check text chunk framing without decompressing or interpreting metadata.
fn valid_png_text(kind: &[u8], body: &[u8]) -> bool {
    let Some(end) = body.iter().position(|byte| *byte == 0) else { return false; };
    if end == 0 || end > 79 { return false; }
    let tail = &body[end + 1..];
    match kind {
        b"tEXt" => true,
        b"zTXt" => tail.len() >= 2 && tail[0] == 0,
        b"iTXt" => {
            if tail.len() < 4 || tail[0] > 1 || tail[1] != 0 { return false; }
            let Some(language_end) = tail[2..].iter().position(|byte| *byte == 0) else { return false; };
            let translated = &tail[2 + language_end + 1..];
            translated.contains(&0)
        }
        _ => false,
    }
}

/// Inspect a still sRGB JXL before reserving resources or reading decoded samples.
pub(crate) fn jxl_properties(source: &Path, expected: &SourceIdentity, inspector: &Path,
    cancelled: &AtomicBool, timeout: Duration) -> io::Result<crate::resource_estimate::ImageDimensions> {
    let snapshot = SourceSnapshot::capture(source, cancelled)?;
    if snapshot.identity != *expected { return Err(invalid("Source changed since it was added to the batch")); }
    let deadline = Instant::now().checked_add(timeout).ok_or_else(|| invalid("Invalid timeout"))?;
    let report = run(inspector, vec!["-v".into(), source.as_os_str().into()], cancelled, deadline)?;
    let info = crate::verification::inspect_jxl_source(&report).map_err(invalid)?;
    snapshot.assert_unchanged(cancelled)?;
    Ok(crate::resource_estimate::ImageDimensions { width: info.width.into(), height: info.height.into(), frames: 1 })
}

/// Re-encode a JXL directly. Independent decodes stay in memory, never as source copies on disk.
pub(crate) fn convert_jxl_with_limit(
    source: &Path, destination_dir: &Path, journal_dir: &Path, tools: Tools<'_>,
    cancelled: &AtomicBool, timeout: Duration, expected: &SourceIdentity,
    encoding: &PngEncoding, output_limit: Option<u64>,
) -> io::Result<ConvertedStage> {
    let deadline = Instant::now().checked_add(timeout).ok_or_else(|| invalid("Invalid timeout"))?;
    let snapshot = SourceSnapshot::capture(source, cancelled)?;
    if snapshot.identity != *expected { return Err(invalid("Source changed since it was added to the batch")); }
    #[cfg(windows)]
    let _source_pin = snapshot.pin_read_only(cancelled)?;
    let report = run(tools.inspector, vec!["-v".into(), source.as_os_str().into()], cancelled, deadline)?;
    let mut info = crate::verification::inspect_jxl_source(&report).map_err(invalid)?;
    let output_depth = encoding.encoder().output_bit_depth.resolve(info.depth);
    let decode_precision = if info.depth > 8 { 16 } else { 8 };
    let remaining = || deadline.checked_duration_since(Instant::now()).filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "JXL verification deadline expired"));
    let samples = (info.width as usize).checked_mul(info.height as usize)
        .and_then(|v| v.checked_mul(if info.has_alpha { 4 } else { 3 }))
        .and_then(|v| v.checked_mul(decode_precision / 8))
        .filter(|v| *v <= 48 * 1024 * 1024).ok_or_else(|| invalid("JXL samples exceed verification size limit"))?;
    let limit = samples.checked_add(samples / 8).and_then(|v| v.checked_add(1024 * 1024))
        .map(|v| v.min(64 * 1024 * 1024)).ok_or_else(|| invalid("JXL verification limit overflow"))?;
    let decode = |path: &Path| -> io::Result<Vec<u8>> {
        crate::process_runner::run_png_verification_binary(tools.decoder,
            &[path.as_os_str().into(), "-".into(), "--output_format=png".into(),
              format!("--bits_per_sample={decode_precision}").into(), "--num_threads=1".into()],
            cancelled, remaining()?, limit).map_err(io::Error::other)
    };
    let original = decode(source)?;
    let stage = crate::batch_staging::create_jxl(destination_dir, journal_dir)?;
    // Direct JXL re-encoding can quantize the codec's internal floating-point
    // image differently from djxl's integer output. For ordinary still images
    // encode the same decoded samples that are used as the exact reference.
    // Retain the native path for extra boxes and non-PNG sample precisions.
    #[cfg(windows)]
    let use_reference = encoding.encoder().distance == 0.0
        && report.lines().any(|line| line.starts_with("JPEG XL image,") && line.contains(", lossy,"))
        && matches!(info.depth, 8 | 16) && output_depth == info.depth
        && crate::verification::jxl_can_use_reference_png(&report);
    #[cfg(not(windows))]
    let use_reference = false;
    if use_reference {
        #[cfg(windows)]
        {
            let args = encoder_arguments(Path::new("-"), Path::new("-"), encoding.encoder(), encoding.threads(), false)
                .into_iter().map(Into::into).collect::<Vec<_>>();
            crate::stage_process::encode_from_png(tools.encoder, &args, &original, &stage,
                output_limit.unwrap_or(16 * 1024 * 1024), cancelled, remaining()?).map_err(io::Error::other)?;
        }
    } else {
        encode_bounded(tools.encoder, encoder_arguments(source, Path::new("-"), encoding.encoder(), encoding.threads(), false)
            .into_iter().map(Into::into).collect(), cancelled, deadline, &stage, output_limit)?;
    }
    let verified = stage.capture_after_encoding(cancelled)?;
    let decoded = decode(stage.path())?;
    info.alpha_proven_opaque |= crate::png_samples::compare_encoded(
        &original, &decoded, encoding.sample_comparison(info.depth), cancelled,
    )?;
    let output_report = run(tools.inspector, vec!["-v".into(), stage.path().as_os_str().into()], cancelled, deadline)?;
    crate::verification::verify_high_depth(&output_report, output_depth, None).map_err(invalid)?;
    if info.has_alpha {
        crate::verification::verify_alpha_depth(&output_report, info.depth).map_err(invalid)?;
    }
    let outcome = verify_original_eligibility(Some(&info), Some(output_depth), true, Some(&output_report));
    if !outcome.verified { return Err(invalid(format!("Output verification failed: {}", outcome.reasons.join("; ")))); }
    verified.assert_unchanged(cancelled)?;
    snapshot.assert_unchanged(cancelled)?;
    Ok(ConvertedStage { stage, verified, source_path: source.to_owned(), source_snapshot: snapshot })
}

/// Inspect the source for resource planning without trusting a stale path.
pub fn png_dimensions(
    source: &Path,
    expected: &SourceIdentity,
    cancelled: &AtomicBool,
) -> io::Result<crate::resource_estimate::ImageDimensions> {
    png_properties(source, expected, cancelled, false).map(|v| v.0)
}
pub(crate) fn png_properties(
    source: &Path,
    expected: &SourceIdentity,
    cancelled: &AtomicBool,
    assume_untagged: bool,
) -> io::Result<(crate::resource_estimate::ImageDimensions, bool)> {
    png_batch_properties(source, expected, cancelled, assume_untagged).map(|(dimensions, notes)| (dimensions, notes.assumed))
}

pub(crate) fn png_batch_properties(
    source: &Path,
    expected: &SourceIdentity,
    cancelled: &AtomicBool,
    assume_untagged: bool,
) -> io::Result<(crate::resource_estimate::ImageDimensions, PngNotes)> {
    let snapshot = SourceSnapshot::capture(source, cancelled)?;
    if snapshot.identity != *expected {
        return Err(invalid("Source changed since it was added to the batch"));
    }
    let (info, notes) = inspect_png_bounded(source, assume_untagged, MAX_SOURCE_BYTES)?;
    snapshot.assert_unchanged(cancelled)?;
    Ok((
        crate::resource_estimate::ImageDimensions {
            width: info.width.into(),
            height: info.height.into(),
            frames: info.frames.into(),
        },
        notes,
    ))
}

fn run(
    executable: &Path,
    args: Vec<OsString>,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> io::Result<String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Conversion deadline expired",
        ));
    }
    let result = run_tool(executable, &args, cancelled, remaining).map_err(io::Error::other)?;
    Ok(format!("{}\n{}", result.stdout, result.stderr))
}

fn encode_bounded(
    executable: &Path,
    args: Vec<OsString>,
    cancelled: &AtomicBool,
    deadline: Instant,
    stage: &StagedOutput,
    output_limit: Option<u64>,
) -> io::Result<()> {
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "Conversion deadline expired"))?;
    if let Some(limit) = output_limit {
        #[cfg(windows)]
        return crate::stage_process::run_to_stage(
            executable, &args, stage, limit, cancelled, remaining,
        )
        .map(|_| ())
        .map_err(io::Error::other);
        #[cfg(not(windows))]
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Streaming stages require Windows",
        ));
    }
    let bytes = crate::process_runner::run_tool_binary(
        executable,
        &args,
        cancelled,
        remaining,
        16 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    stage.write_bounded(&bytes, 16 * 1024 * 1024, cancelled)
}

/// Runs only on a worker thread. Failure leaves the source and any owned stage
/// in place; no original, output, or temporary is ever removed here.
pub fn convert_png(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    tools: Tools<'_>,
    cancelled: &AtomicBool,
    timeout: Duration,
) -> io::Result<ConvertedStage> {
    convert_png_checked(
        source,
        destination_dir,
        journal_dir,
        tools,
        cancelled,
        timeout,
        None,
    )
}

/// As above, additionally reject any source whose current full identity differs
/// from the one captured when the batch was accepted.
pub fn convert_png_checked(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    tools: Tools<'_>,
    cancelled: &AtomicBool,
    timeout: Duration,
    expected: Option<&SourceIdentity>,
) -> io::Result<ConvertedStage> {
    convert_png_with_settings(
        source,
        destination_dir,
        journal_dir,
        tools,
        cancelled,
        timeout,
        expected,
        &PngEncoding::default(),
    )
}

pub fn convert_png_with_settings(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    tools: Tools<'_>,
    cancelled: &AtomicBool,
    timeout: Duration,
    expected: Option<&SourceIdentity>,
    encoding: &PngEncoding,
) -> io::Result<ConvertedStage> {
    convert_png_with_limit(
        source,
        destination_dir,
        journal_dir,
        tools,
        cancelled,
        timeout,
        expected,
        encoding,
        None,
    )
}
pub(crate) fn convert_png_with_limit(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    tools: Tools<'_>,
    cancelled: &AtomicBool,
    timeout: Duration,
    expected: Option<&SourceIdentity>,
    encoding: &PngEncoding,
    output_limit: Option<u64>,
) -> io::Result<ConvertedStage> {
    convert_png_with_budget(source, destination_dir, journal_dir, tools, cancelled, timeout,
        expected, encoding, output_limit, crate::png_samples::STANDARD)
}

pub(crate) fn convert_png_with_budget(
    source: &Path,
    destination_dir: &Path,
    journal_dir: &Path,
    tools: Tools<'_>,
    cancelled: &AtomicBool,
    timeout: Duration,
    expected: Option<&SourceIdentity>,
    encoding: &PngEncoding,
    output_limit: Option<u64>,
    limits: crate::png_samples::Limits,
) -> io::Result<ConvertedStage> {
    if !source.is_absolute() || crate::image_signature::extension(source)? != "png" {
        return Err(invalid("Expected an absolute PNG source path"));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid timeout"))?;
    let snapshot = SourceSnapshot::capture(source, cancelled)?;
    if expected.is_some_and(|identity| *identity != snapshot.identity) {
        return Err(invalid("Source changed since it was added to the batch"));
    }
    let (info, notes) = inspect_png_bounded(source, encoding.assumes_untagged_srgb(), limits.encoded as u64)?;
    let png_limit = limits.decoder_limit(&info)?;
    let output_depth = encoding.encoder().output_bit_depth.resolve(info.depth);
    #[cfg(windows)]
    let _source_pin = snapshot.pin_read_only(cancelled)?;
    snapshot.assert_unchanged(cancelled)?;
    let stage = crate::batch_staging::create_jxl(destination_dir, journal_dir)?;
    let stage_path = stage.path().to_owned();
    let perform = || -> io::Result<VerifiedStage> {
        let normalized = normalize_png_color_chunks(source, limits.encoded as u64, notes.assumed)?;
        if let Some(png) = normalized {
            #[cfg(windows)]
            {
                let args = encoder_arguments(Path::new("-"), Path::new("-"), encoding.encoder(), encoding.threads(), false)
                    .into_iter().map(Into::into).collect::<Vec<_>>();
                let remaining = deadline.checked_duration_since(Instant::now()).filter(|v| !v.is_zero())
                    .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "PNG encoding deadline expired"))?;
                crate::stage_process::encode_from_png(tools.encoder, &args, &png, &stage,
                    output_limit.unwrap_or(16 * 1024 * 1024), cancelled, remaining).map_err(io::Error::other)?;
            }
            #[cfg(not(windows))]
            { let _ = png; return Err(io::Error::new(io::ErrorKind::Unsupported, "Streaming stages require Windows")); }
        } else {
            encode_bounded(tools.encoder,
                encoder_arguments(source, Path::new("-"), encoding.encoder(), encoding.threads(), false)
                    .into_iter().map(Into::into).collect(),
                cancelled, deadline, &stage, output_limit)?;
        }
        let verified = stage.capture_after_encoding(cancelled)?;
        if verified.identity().size == 0 {
            return Err(invalid("Encoder produced empty output"));
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, "PNG verification deadline expired")
            })?;
        let decoded = crate::process_runner::run_png_verification_binary(
            tools.decoder,
            &[
                stage_path.as_os_str().into(),
                "-".into(),
                "--output_format=png".into(),
                format!("--bits_per_sample={}", info.depth).into(),
                "--num_threads=1".into(),
            ],
            cancelled,
            remaining,
            png_limit,
        )
        .map_err(io::Error::other)?;
        let alpha_proven_opaque = crate::png_samples::compare_file_with_limits(
            source,
            &decoded,
            encoding.sample_comparison(info.depth),
            cancelled,
            limits,
        )?;
        let mut verified_info = info.clone();
        verified_info.alpha_proven_opaque |= alpha_proven_opaque;
        let inspection = run(
            tools.inspector,
            vec!["-v".into(), stage_path.as_os_str().into()],
            cancelled,
            deadline,
        )?;
        crate::verification::verify_high_depth(&inspection, output_depth, None).map_err(invalid)?;
        if info.has_alpha {
            crate::verification::verify_alpha_depth(&inspection, info.depth).map_err(invalid)?;
        }
        let outcome =
            verify_original_eligibility(Some(&verified_info), Some(output_depth), true, Some(&inspection));
        if !outcome.verified {
            return Err(invalid(format!(
                "Output verification failed: {}",
                outcome.reasons.join("; ")
            )));
        }
        verified.assert_unchanged(cancelled)?;
        snapshot.assert_unchanged(cancelled)?;
        Ok(verified)
    };
    let verified = perform().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("{error} (temporary output at {})", stage_path.display()),
        )
    })?;
    Ok(ConvertedStage {
        stage,
        verified,
        source_path: source.to_owned(),
        source_snapshot: snapshot,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    #[ignore = "requires explicitly selected read-only PNG sources"]
    fn selected_pngs_convert_with_metadata_verification() {
        let root = std::env::temp_dir().join(format!("selected-pngs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let cancel = AtomicBool::new(false);
        let mut settings = PngEncoding::default().encoder().clone();
        settings.distance = 1.0;
        settings.effort = 7;
        settings.math_mode = "vardct".into();
        settings.force_vardct = true;
        let encoding = PngEncoding::new(settings, 1).unwrap().with_untagged_srgb(true);
        let paths = std::env::var_os("JXL_TEST_PNGS").expect("PNG sources");
        for source in std::env::split_paths(&paths) {
            let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
            let (dimensions, _) = png_properties(&source, &identity, &cancel, true).unwrap();
            let limits = crate::png_samples::Limits::for_batch(dimensions.width, dimensions.height).unwrap();
            let resources = crate::resource_estimate::estimate(identity.size, 512, Some(dimensions)).unwrap();
            assert!(crate::resource_estimate::available_memory().unwrap() >= resources.memory_bytes + 1024 * 1024 * 1024);
            for candidate in [&encoding, &crate::near_comparison::lossless(&encoding).unwrap()] {
                let result = convert_png_with_budget(&source, &root, &root.join("journal"), Tools {
                    encoder: &bin.join("cjxl.exe"), decoder: &bin.join("djxl.exe"), inspector: &bin.join("jxlinfo.exe"),
                }, &cancel, Duration::from_secs(180), Some(&identity), candidate, Some(resources.output_bytes), limits)
                    .unwrap_or_else(|error| panic!("{}: {error}", source.display()));
                eprintln!("{} distance {} verified {} bytes", source.display(), candidate.encoder().distance, result.output_bytes());
                result.discard().unwrap();
            }
            assert_eq!(SourceSnapshot::capture(&source, &cancel).unwrap().identity, identity);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn png_gamma_must_match_srgb_and_not_be_duplicated() {
        let root = std::env::temp_dir().join(format!("png-gamma-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        for (name, tagged, values, accepted) in [
            ("standard", true, vec![45455u32], true),
            ("gamma045", false, vec![45000u32], true),
            ("gamma045-conflict", true, vec![45000u32], false),
            ("gamma045-duplicate", false, vec![45000u32, 45000], false),
            ("conflicting", true, vec![50000u32], false),
            ("duplicate", true, vec![45455u32, 45455], false),
            ("untagged", false, vec![45455u32], true),
        ] {
            let path = root.join(format!("{name}.png"));
            let mut file = File::create(&path).unwrap();
            let mut encoder = png::Encoder::new(&mut file, 1, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            if tagged {
                encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            }
            let mut writer = encoder.write_header().unwrap();
            for gamma in values {
                writer.write_chunk(png::chunk::ChunkType(*b"gAMA"), &gamma.to_be_bytes()).unwrap();
            }
            writer.write_image_data(&[1, 2, 3]).unwrap();
            drop(writer);
            drop(file);
            assert_eq!(inspect_png(&path, true).is_ok(), accepted, "{name}");
            if name == "gamma045" {
                assert!(inspect_png(&path, false).is_err());
                assert!(normalize_png_color_chunks(&path, 4096, true).unwrap().is_none());
            }
            if name == "untagged" {
                assert!(inspect_png(&path, false).is_err());
                assert!(inspect_png(&path, true).unwrap().1);
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn png_background_and_time_chunks_are_validated() {
        let root = std::env::temp_dir().join(format!("png-ancillary-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        for (name, bg, time, valid) in [
            ("valid", vec![0, 255, 0, 255, 0, 255], vec![7, 223, 7, 10, 19, 0, 48], true),
            ("bad-background", vec![1, 0, 0, 255, 0, 255], vec![7, 223, 7, 10, 19, 0, 48], false),
            ("bad-time", vec![0, 255, 0, 255, 0, 255], vec![7, 223, 13, 10, 19, 0, 48], false),
        ] {
            let path = root.join(format!("{name}.png"));
            let mut file = File::create(&path).unwrap();
            let mut encoder = png::Encoder::new(&mut file, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().unwrap();
            writer.write_chunk(png::chunk::ChunkType(*b"bKGD"), &bg).unwrap();
            writer.write_chunk(png::chunk::ChunkType(*b"tIME"), &time).unwrap();
            writer.write_image_data(&[1, 2, 3, 255]).unwrap();
            drop(writer); drop(file);
            assert_eq!(inspect_png(&path, true).is_ok(), valid, "{name}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn png_chromaticities_must_be_srgb_and_unique() {
        let root = std::env::temp_dir().join(format!("png-chrm-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        for (name, values, copies, valid) in [
            ("rounded", [31269u32, 32899, 63999, 33001, 30000, 60000, 15000, 5999], 1, true),
            ("different", [31270u32, 32900, 68000, 33000, 30000, 60000, 15000, 6000], 1, false),
            ("duplicate", [31270u32, 32900, 64000, 33000, 30000, 60000, 15000, 6000], 2, false),
        ] {
            let path = root.join(format!("{name}.png"));
            let mut file = File::create(&path).unwrap();
            let mut encoder = png::Encoder::new(&mut file, 1, 1);
            encoder.set_color(png::ColorType::Rgb);
            let mut writer = encoder.write_header().unwrap();
            let bytes: Vec<u8> = values.into_iter().flat_map(u32::to_be_bytes).collect();
            for _ in 0..copies { writer.write_chunk(png::chunk::ChunkType(*b"cHRM"), &bytes).unwrap(); }
            writer.write_image_data(&[1, 2, 3]).unwrap();
            drop(writer); drop(file);
            assert_eq!(inspect_png(&path, true).is_ok(), valid, "{name}");
            assert!(inspect_png(&path, false).is_err());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn png_windows_srgb_profile_is_accepted_but_mutated_profile_is_not() {
        use std::io::Write;
        let profile = match std::fs::read(r"C:\Windows\System32\spool\drivers\color\sRGB Color Space Profile.icm") {
            Ok(profile) if crate::srgb_profile::is_windows_srgb(&profile) => profile,
            _ => return,
        };
        let root = std::env::temp_dir().join(format!("png-profile-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        for (name, changed) in [("recognized", false), ("changed", true)] {
            let mut data = profile.clone();
            if changed { data[100] ^= 1; }
            let mut compressor = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            compressor.write_all(&data).unwrap();
            let mut chunk = b"ICC profile\0\0".to_vec();
            chunk.extend(compressor.finish().unwrap());
            let path = root.join(format!("{name}.png"));
            let mut file = File::create(&path).unwrap();
            let mut encoder = png::Encoder::new(&mut file, 1, 1);
            encoder.set_color(png::ColorType::Rgb);
            let mut writer = encoder.write_header().unwrap();
            writer.write_chunk(png::chunk::ChunkType(*b"iCCP"), &chunk).unwrap();
            writer.write_image_data(&[1, 2, 3]).unwrap();
            drop(writer); drop(file);
            assert_eq!(inspect_png(&path, false).is_ok(), !changed, "{name}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires explicitly selected read-only source and empty destination"]
    fn verifies_real_jpeg_without_copying_its_source() {
        let source = std::path::PathBuf::from(std::env::var_os("JXL_TEST_REAL_SOURCE").expect("source"));
        let destination = std::path::PathBuf::from(std::env::var_os("JXL_TEST_DEST_DIR").expect("destination"));
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let journal = std::env::temp_dir().join(format!("jxl-real-source-journal-{}", uuid::Uuid::new_v4()));
        let cancel = AtomicBool::new(false);
        let before = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let batch = crate::batch_staging::Batch::default();
        let converted = batch.prepare(source.clone(), None, || {
            convert_jpeg_lossless(&source, &destination, &journal, &bin.join("cjxl.exe"), &bin.join("djxl.exe"), &cancel, Duration::from_secs(120), &before)
        }).unwrap();
        let stage_path = converted.stage.path().to_owned();
        assert_eq!(stage_path.parent().unwrap().parent().unwrap(), crate::output_transaction::drive_root(&source).unwrap().join("_JXLBC_Temp"));
        assert!(stage_path.is_file());
        assert_eq!(SourceSnapshot::capture(&source, &cancel).unwrap().identity, before);
        drop(converted);
        drop(batch);
        assert!(!stage_path.exists(), "unpublished test output should be cleaned");
        std::fs::remove_dir_all(journal).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn real_gray_rgb_and_alpha_png_depths_are_independently_verified() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (encoder, decoder, inspector) = (
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if [&encoder, &decoder, &inspector]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("png-depths-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let cancel = AtomicBool::new(false);
        for depth in [png::BitDepth::Eight, png::BitDepth::Sixteen] {
            for color in [
                png::ColorType::Grayscale,
                png::ColorType::GrayscaleAlpha,
                png::ColorType::Rgb,
                png::ColorType::Rgba,
            ] {
                let source = root.join(format!("{depth:?}-{color:?}.png"));
                let channels = match color {
                    png::ColorType::Grayscale => 1,
                    png::ColorType::GrayscaleAlpha => 2,
                    png::ColorType::Rgb => 3,
                    png::ColorType::Rgba => 4,
                    _ => unreachable!(),
                };
                let mut samples = Vec::new();
                for i in 0..(13 * 7 * channels) {
                    if depth == png::BitDepth::Eight {
                        samples.push(((i * 29) % 256) as u8);
                    } else {
                        samples.extend((((i * 911) % 65536) as u16).to_be_bytes());
                    }
                }
                {
                    let mut out = std::fs::File::create(&source).unwrap();
                    let mut png = png::Encoder::new(&mut out, 13, 7);
                    png.set_color(color);
                    png.set_depth(depth);
                    png.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
                    png.write_header()
                        .unwrap()
                        .write_image_data(&samples)
                        .unwrap();
                }
                let before = std::fs::read(&source).unwrap();
                let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
                for (distance, explicit_depth) in [(0.0, None), (1.0, None), (1.0, Some(if depth == png::BitDepth::Eight { 10 } else { 12 }))] {
                    let mut settings = PngEncoding::default().encoder().clone();
                    settings.distance = distance;
                    if distance > 0.0 {
                        settings.math_mode = "vardct".into();
                        settings.force_vardct = true;
                    }
                    if let Some(bits) = explicit_depth {
                        settings.output_bit_depth = OutputBitDepth::Bits(bits);
                        settings.progressive = true;
                        settings.group_order = "center".into();
                        settings.faster_decoding = 2;
                        settings.buffering = "streaming".into();
                    }
                    let encoding = PngEncoding::new(settings, 1).unwrap();
                    let result = convert_png_with_limit(
                        &source,
                        &root,
                        &root.join("journal"),
                        Tools {
                            encoder: &encoder,
                            decoder: &decoder,
                            inspector: &inspector,
                        },
                        &cancel,
                        Duration::from_secs(60),
                        Some(&identity),
                        &encoding,
                        Some(16 * 1024 * 1024),
                    )
                    .unwrap();
                    result.verified.assert_unchanged(&cancel).unwrap();
                    drop(result);
                    assert_eq!(std::fs::read(&source).unwrap(), before);
                }
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn real_indexed_png_expands_samples_and_transparency_at_all_depths() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (encoder, decoder, inspector) = (
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if [&encoder, &decoder, &inspector]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("png-indexed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let cancel = AtomicBool::new(false);
        for (depth, bits) in [
            (png::BitDepth::One, 1usize),
            (png::BitDepth::Two, 2),
            (png::BitDepth::Four, 4),
            (png::BitDepth::Eight, 8),
        ] {
            for alpha in [false, true] {
                let source = root.join(format!("{bits}-{alpha}.png"));
                let mut row = vec![0u8; (8 * bits + 7) / 8];
                for x in 0..8 {
                    let shift = 8 - bits - (x * bits % 8);
                    row[x * bits / 8] |= ((x % 2) as u8) << shift;
                }
                let pixels = [row.as_slice(), row.as_slice()].concat();
                {
                    let mut out = std::fs::File::create(&source).unwrap();
                    let mut png = png::Encoder::new(&mut out, 8, 2);
                    png.set_color(png::ColorType::Indexed);
                    png.set_depth(depth);
                    png.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
                    png.set_palette(vec![4, 20, 200, 220, 70, 13]);
                    if alpha {
                        png.set_trns(vec![0, 180]);
                    }
                    png.write_header()
                        .unwrap()
                        .write_image_data(&pixels)
                        .unwrap();
                }
                let before = std::fs::read(&source).unwrap();
                let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
                for distance in [0.0, 1.0] {
                    let mut settings = PngEncoding::default().encoder().clone();
                    settings.distance = distance;
                    if distance > 0.0 {
                        settings.math_mode = "vardct".into();
                        settings.force_vardct = true;
                    }
                    let encoding = PngEncoding::new(settings, 1).unwrap();
                    let stage = convert_png_with_limit(
                        &source,
                        &root,
                        &root.join("journal"),
                        Tools {
                            encoder: &encoder,
                            decoder: &decoder,
                            inspector: &inspector,
                        },
                        &cancel,
                        Duration::from_secs(30),
                        Some(&identity),
                        &encoding,
                        Some(16 * 1024 * 1024),
                    )
                    .unwrap();
                    drop(stage);
                    assert_eq!(std::fs::read(&source).unwrap(), before);
                }
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn streamed_png_encoder_supports_output_larger_than_legacy_cap() {
        use std::io::Write;
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (encoder, decoder, inspector) = (
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if [&encoder, &decoder, &inspector]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-stream-large-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("noise.png");
        let mut pixels = vec![0u8; 2500 * 2500 * 3];
        let mut state = 0x1234_5678u32;
        for pixel in &mut pixels {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *pixel = state as u8;
        }
        {
            let mut file = std::fs::File::create(&source).unwrap();
            let mut png = png::Encoder::new(&mut file, 2500, 2500);
            png.set_color(png::ColorType::Rgb);
            png.set_depth(png::BitDepth::Eight);
            png.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            let mut writer = png.write_header().unwrap();
            writer.write_image_data(&pixels).unwrap();
            drop(writer);
            file.flush().unwrap();
        }
        let cancel = AtomicBool::new(false);
        let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let converted = convert_png_with_limit(
            &source,
            &root,
            &root.join("journal"),
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &cancel,
            Duration::from_secs(120),
            Some(&identity),
            &PngEncoding::default(),
            Some(64 * 1024 * 1024),
        )
        .unwrap();
        assert!(converted.verified.identity().size > 16 * 1024 * 1024);
        assert_eq!(
            SourceSnapshot::capture(&source, &cancel).unwrap().identity,
            identity
        );
        drop(converted);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn streamed_png_enforces_small_cap_and_retains_original() {
        let (encoder, decoder, inspector) = (bin("cjxl.exe"), bin("djxl.exe"), bin("jxlinfo.exe"));
        if !encoder.is_file() || !decoder.is_file() || !inspector.is_file() {
            return;
        }
        let root = temp();
        let source = root.join("input.png");
        fs::write(&source, PNG).unwrap();
        let cancel = AtomicBool::new(false);
        let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let result = convert_png_with_limit(
            &source,
            &root,
            &root.join("journal"),
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &cancel,
            Duration::from_secs(30),
            Some(&identity),
            &PngEncoding::default(),
            Some(10),
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&source).unwrap(), PNG);
        let stages: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with(".tmp.jxl"))
            })
            .collect();
        assert_eq!(stages.len(), 1);
        assert!(fs::metadata(&stages[0]).unwrap().len() <= 10);
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn jfif_lossless_pixels_require_assumption_and_exact_independent_decode() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (magick, encoder, decoder, inspector) = (
            bin.join("imagemagick/magick.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if [&magick, &encoder, &decoder, &inspector]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-jfif-pixels-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.jpg");
        let cancel = AtomicBool::new(false);
        run_tool(
            &magick,
            &[
                "-size".into(),
                "4x4".into(),
                "xc:red".into(),
                "-interlace".into(),
                "none".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let original = std::fs::read(&source).unwrap();
        let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let tools = || Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        assert!(convert_jfif_pixels_lossless(
            &source,
            &root,
            &root.join("journal"),
            tools(),
            &magick,
            false,
            &cancel,
            Duration::from_secs(30),
            &identity
        )
        .is_err());
        // An unavailable verifier fails after encoding has created the stage.
        let journal = root.join("journal");
        let missing_decoder = root.join("missing-djxl.exe");
        assert!(convert_jfif_pixels_with_limit(
            &source,
            &root,
            &journal,
            Tools { decoder: &missing_decoder, ..tools() },
            &magick,
            true,
            &cancel,
            Duration::from_secs(30),
            &identity,
            7,
            None,
        )
        .is_err());
        assert_eq!(fs::read_dir(&journal).unwrap().count(), 0);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        assert_eq!(fs::read(&source).unwrap(), original);
        let converted = convert_jfif_pixels_lossless(
            &source,
            &root,
            &root.join("journal"),
            tools(),
            &magick,
            true,
            &cancel,
            Duration::from_secs(30),
            &identity,
        )
        .unwrap();
        assert!(converted.verified.identity().size > 0);
        let receipt =
            crate::output_commit::commit_png(converted, &source, &root.join("out.jxl"), &cancel)
                .unwrap();
        assert!(
            crate::output_commit::review_intent(&receipt.intent_path)
                .unwrap()
                .completion_marker_present
        );
        assert_eq!(std::fs::read(&source).unwrap(), original);
        let mut untrusted = original.clone();
        untrusted.splice(2..2, [0xff, 0xe1, 0, 2]);
        std::fs::write(&source, &untrusted).unwrap();
        assert!(convert_jfif_pixels_lossless(
            &source,
            &root,
            &root.join("journal"),
            tools(),
            &magick,
            true,
            &cancel,
            Duration::from_secs(30),
            &identity
        )
        .is_err());
        let changed = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        assert!(convert_jfif_pixels_lossless(
            &source,
            &root,
            &root.join("journal"),
            tools(),
            &magick,
            true,
            &cancel,
            Duration::from_secs(30),
            &changed
        )
        .is_err());
        assert_eq!(std::fs::read(&source).unwrap(), untrusted);
        std::fs::remove_dir_all(root).unwrap();
    }
    use std::{fs, path::PathBuf};
    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0, 0, 0, 12,
        73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0,
        0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    #[test]
    fn bmp_lossless_pipe_comparison_preserves_source() {
        let (encoder, decoder, inspector) = (bin("cjxl.exe"), bin("djxl.exe"), bin("jxlinfo.exe"));
        if !encoder.is_file() || !decoder.is_file() || !inspector.is_file() {
            return;
        }
        let root = temp();
        let source = root.join("source.bmp");
        let mut data = vec![0u8; 70];
        data[..2].copy_from_slice(b"BM");
        data[2..6].copy_from_slice(&70u32.to_le_bytes());
        data[10..14].copy_from_slice(&54u32.to_le_bytes());
        data[14..18].copy_from_slice(&40u32.to_le_bytes());
        data[18..22].copy_from_slice(&2i32.to_le_bytes());
        data[22..26].copy_from_slice(&2i32.to_le_bytes());
        data[26..28].copy_from_slice(&1u16.to_le_bytes());
        data[28..30].copy_from_slice(&24u16.to_le_bytes());
        data[34..38].copy_from_slice(&16u32.to_le_bytes());
        data[54..62].copy_from_slice(&[255, 0, 0, 255, 255, 255, 0, 0]);
        data[62..70].copy_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
        fs::write(&source, &data).unwrap();
        let cancel = AtomicBool::new(false);
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let id = snapshot.identity.clone();
        drop(snapshot);
        assert!(convert_bmp_lossless(
            &source,
            &root,
            &root.join("journal"),
            &root,
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector
            },
            false,
            &cancel,
            Duration::from_secs(30),
            &id
        )
        .is_err());
        let result = convert_bmp_lossless(
            &source,
            &root,
            &root.join("journal"),
            &root,
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            true,
            &cancel,
            Duration::from_secs(30),
            &id,
        )
        .unwrap();
        result.verified.assert_unchanged(&cancel).unwrap();
        assert_eq!(fs::read(&source).unwrap(), data);
        drop(result);
        // Top-down BMP uses the same displayed sample order.
        data[22..26].copy_from_slice(&(-2i32).to_le_bytes());
        let first: [u8; 8] = data[54..62].try_into().unwrap();
        let second: [u8; 8] = data[62..70].try_into().unwrap();
        data[54..62].copy_from_slice(&second);
        data[62..70].copy_from_slice(&first);
        fs::write(&source, &data).unwrap();
        let top = SourceSnapshot::capture(&source, &cancel)
            .unwrap()
            .identity
            .clone();
        let top_result = convert_bmp_lossless(
            &source,
            &root,
            &root.join("journal"),
            &root,
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            true,
            &cancel,
            Duration::from_secs(30),
            &top,
        )
        .unwrap();
        top_result.verified.assert_unchanged(&cancel).unwrap();
        drop(top_result);
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            convert_bmp_lossless(
                &source,
                &root,
                &root.join("journal"),
                &root,
                Tools {
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector
                },
                true,
                &cancelled,
                Duration::from_secs(30),
                &top
            )
            .err()
            .unwrap()
            .kind(),
            io::ErrorKind::Interrupted
        );
        data[54] = 21;
        fs::write(&source, &data).unwrap();
        assert!(convert_bmp_lossless(
            &source,
            &root,
            &root.join("journal"),
            &root,
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector
            },
            true,
            &cancel,
            Duration::from_secs(30),
            &top
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), data);
        fs::remove_dir_all(root).unwrap();
    }
    fn temp() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "jxl-pixel-conversion-test-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir(&p).unwrap();
        p
    }
    fn bin(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin")
            .join(name)
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires explicitly supplied real JXL source"]
    fn reencodes_real_jxl_without_touching_original() {
        let source = PathBuf::from(std::env::var_os("JXL_TEST_JXL_SOURCE").unwrap());
        let root = temp();
        let cancel = AtomicBool::new(false);
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        for distance in [0.0, 0.1] {
            let mut settings = PngEncoding::default().encoder().clone();
            settings.distance = distance;
            settings.math_mode = if distance == 0.0 { "modular" } else { "vardct" }.into();
            settings.force_vardct = true; settings.effort = 7;
            let encoding = PngEncoding::new(settings, 1).unwrap();
            let result = convert_jxl_with_limit(&source, &root, &root.join("journal"),
                Tools { encoder: &bin("cjxl.exe"), decoder: &bin("djxl.exe"), inspector: &bin("jxlinfo.exe") },
                &cancel, Duration::from_secs(120), &snapshot.identity, &encoding, Some(64 * 1024 * 1024)).unwrap();
            assert!(result.verified.identity().size > 0);
            drop(result);
            snapshot.assert_unchanged(&cancel).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires an explicitly supplied real PNG"]
    fn converts_real_metadata_png_read_only() {
        let input = PathBuf::from(std::env::var_os("JXL_TEST_PNG_SOURCE").expect("set JXL_TEST_PNG_SOURCE"));
        let root = temp();
        let cancel = AtomicBool::new(false);
        let snapshot = SourceSnapshot::capture(&input, &cancel).unwrap();
        let mut settings = PngEncoding::default().encoder().clone();
        settings.distance = 1.0;
        settings.effort = 5;
        settings.math_mode = "vardct".into();
        settings.force_vardct = true;
        if std::env::var_os("JXL_TEST_PHOTON_NOISE").is_some() {
            settings.noise = true;
            settings.noise_iso = 100.0;
        }
        let encoding = PngEncoding::new(settings, 1).unwrap().with_untagged_srgb(true);
        let converted = convert_png_with_limit(
            &input, &root, &root.join("journal"),
            Tools { encoder: &bin("cjxl.exe"), decoder: &bin("djxl.exe"), inspector: &bin("jxlinfo.exe") },
            &cancel, Duration::from_secs(120), Some(&snapshot.identity), &encoding, None,
        ).unwrap();
        assert!(converted.verified.identity().size > 0);
        drop(converted);
        snapshot.assert_unchanged(&cancel).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn converts_a_tagged_png_and_checks_independent_tools() {
        let encoder = bin("cjxl.exe");
        let decoder = bin("djxl.exe");
        let inspector = bin("jxlinfo.exe");
        if !encoder.is_file() || !decoder.is_file() || !inspector.is_file() {
            eprintln!("Native tools unavailable; conversion fixture skipped");
            return;
        }
        let root = temp();
        let input = root.join("source.png");
        fs::write(&input, PNG).unwrap();
        let result = convert_png(
            &input,
            &root,
            &root.join("journal"),
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        assert!(result.verified.identity().size > 0);
        assert!(result.stage.path().is_file());
        assert_eq!(fs::read(&input).unwrap(), PNG);
        drop(result);
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn verified_png_stage_can_be_published_without_touching_source() {
        let (encoder, decoder, inspector) = (bin("cjxl.exe"), bin("djxl.exe"), bin("jxlinfo.exe"));
        if !encoder.is_file() || !decoder.is_file() || !inspector.is_file() {
            return;
        }
        let root = temp();
        let input = root.join("source.png");
        fs::write(&input, PNG).unwrap();
        let cancel = AtomicBool::new(false);
        let converted = convert_png(
            &input,
            &root,
            &root.join("journal"),
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let expected = converted.verified.identity().clone();
        drop(converted.verified);
        let output = root.join("result.jxl");
        crate::output_publish::publish_no_clobber(&converted.stage, &expected, &output, &cancel)
            .unwrap();
        assert!(output.is_file());
        assert_eq!(fs::read(&input).unwrap(), PNG);
        drop(converted.stage);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_untagged_or_malformed_png_without_touching_source() {
        let root = temp();
        let input = root.join("source.png");
        fs::write(&input, b"not a png").unwrap();
        let missing = root.join("missing.exe");
        assert!(convert_png(
            &input,
            &root,
            &root.join("journal"),
            Tools {
                encoder: &missing,
                decoder: &missing,
                inspector: &missing
            },
            &AtomicBool::new(false),
            Duration::from_secs(1)
        )
        .is_err());
        assert_eq!(fs::read(&input).unwrap(), b"not a png");
        assert!(!root.join("journal").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn failed_encoder_retains_original_and_owned_stage() {
        let root = temp();
        let input = root.join("source.png");
        fs::write(&input, PNG).unwrap();
        let missing = root.join("missing.exe");
        let result = convert_png(
            &input,
            &root,
            &root.join("journal"),
            Tools {
                encoder: &missing,
                decoder: &missing,
                inspector: &missing,
            },
            &AtomicBool::new(false),
            Duration::from_secs(1),
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&input).unwrap(), PNG);
        assert_eq!(fs::read_dir(root.join("journal")).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_independent_decode_keeps_source_and_stage() {
        let encoder = bin("cjxl.exe");
        if !encoder.is_file() {
            eprintln!("Native encoder unavailable; conversion fixture skipped");
            return;
        }
        let root = temp();
        let input = root.join("source.png");
        fs::write(&input, PNG).unwrap();
        let missing = root.join("missing.exe");
        let result = convert_png(
            &input,
            &root,
            &root.join("journal"),
            Tools {
                encoder: &encoder,
                decoder: &missing,
                inspector: &missing,
            },
            &AtomicBool::new(false),
            Duration::from_secs(30),
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&input).unwrap(), PNG);
        assert_eq!(fs::read_dir(root.join("journal")).unwrap().count(), 1);
        assert!(fs::read_dir(&root)
            .unwrap()
            .filter_map(Result::ok)
            .any(
                |entry| entry.path().extension().is_some_and(|ext| ext == "jxl")
                    && entry.metadata().unwrap().len() > 0
            ));
        fs::remove_dir_all(root).unwrap();
    }
}
