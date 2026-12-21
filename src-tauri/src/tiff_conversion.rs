//! Private TIFF-to-JXL conversion, with independently decoded pinned samples.
//! No IPC or original-action capability is provided.
use crate::{
    output_transaction::{StagedOutput, VerifiedStage},
    pixel_conversion::{PngEncoding, Tools},
    source_identity::{SourceIdentity, SourceSnapshot},
    tiff_reference::Reference,
    verification::{
        verify_alpha_depth, verify_exact_orientation, verify_high_depth,
        verify_original_eligibility, SourceInfo,
    },
};
use std::{
    borrow::Cow,
    ffi::OsString,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
const PNG_LIMIT: usize = 160 * 1024 * 1024;
pub(crate) struct TiffStage {
    stage: StagedOutput,
    verified: VerifiedStage,
    source_path: PathBuf,
    snapshot: SourceSnapshot,
    depth: u8,
    lossy: bool,
    pub(crate) has_icc: bool,
    pub(crate) has_ancillary: bool,
    pub(crate) color_normalized: bool,
}
impl crate::near_comparison::Candidate for TiffStage {
    fn bytes(&self) -> u64 { self.verified.identity().size }
    fn discard_candidate(self) -> io::Result<()> {
        let Self { stage, verified, .. } = self;
        crate::near_comparison::discard(stage, verified)
    }
}
impl TiffStage {
    pub(crate) async fn for_publication(self, cancel: &AtomicBool) -> io::Result<Self> {
        let Self {
            stage,
            verified,
            source_path,
            snapshot,
            depth,
            lossy,
            has_icc,
            has_ancillary,
            color_normalized,
        } = self;
        let (stage, verified, snapshot) =
            crate::publication_phase::Detached::new(stage, verified, snapshot)
                .resume(cancel)
                .await?;
        Ok(Self {
            stage,
            verified,
            source_path,
            snapshot,
            depth,
            lossy,
            has_icc,
            has_ancillary,
            color_normalized,
        })
    }

    pub(crate) fn into_parts(
        self,
    ) -> (
        (StagedOutput, VerifiedStage, PathBuf, SourceSnapshot),
        u8,
        bool,
    ) {
        (
            (self.stage, self.verified, self.source_path, self.snapshot),
            self.depth,
            self.lossy,
        )
    }
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "TIFF conversion timed out"))
}
struct Bounded(Vec<u8>);
impl Write for Bounded {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > PNG_LIMIT.saturating_sub(self.0.len()) {
            return Err(invalid("TIFF intermediate exceeds limit"));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn verify_profile(
    mut scratch: crate::restricted_scratch::RestrictedScratch,
    expected: &[u8],
    protected: &[SourceIdentity],
    cancel: &AtomicBool,
) -> io::Result<()> {
    let path = scratch.path.join("original.icc");
    let snapshot = SourceSnapshot::capture(&path, cancel)?;
    let pin = snapshot.pin_read_only(cancel)?;
    let mut profile = Vec::new();
    File::open(&path)?
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut profile)?;
    pin.assert_unchanged(cancel)?;
    drop(pin);
    scratch.register(&path, &snapshot.identity)?;
    drop(snapshot);
    scratch.seal()?;
    scratch.cleanup(protected)?;
    if profile != expected {
        return Err(invalid("TIFF and JPEG XL ICC profiles differ"));
    }
    Ok(())
}

pub(crate) fn verify_report(reference: &Reference, report: &str) -> io::Result<()> {
    verify_report_with_normalization(reference, report, false)
}

fn verify_report_with_normalization(reference: &Reference, report: &str, normalized: bool) -> io::Result<()> {
    verify_high_depth(report, reference.depth, None).map_err(invalid)?;
    if !verify_exact_orientation(report, 1) {
        return Err(invalid("TIFF output orientation differs"));
    }
    let extra_channels = format!("Number of extra channels: {}", u8::from(reference.alpha));
    for (field, expected) in [
        ("Have animation:", "Have animation: 0"),
        ("Number of extra channels:", extra_channels.as_str()),
        ("Number of color channels:", "Number of color channels: 3"),
    ] {
        let lines = report
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with(field));
        if !lines.eq([expected]) {
            return Err(invalid("TIFF output frame or channel layout differs"));
        }
    }
    verify_alpha_depth(report, reference.depth).map_err(invalid)?;
    if reference.icc.is_none() || normalized {
        let info = SourceInfo {
            width: reference.width,
            height: reference.height,
            orientation: 1,
            frames: 1,
            depth: reference.depth,
            has_alpha: reference.alpha,
            alpha_proven_opaque: !reference.alpha,
            colorspace: "sRGB".into(),
            profiles: vec![],
            source_srgb_proven: true,
        };
        if !verify_original_eligibility(Some(&info), Some(reference.depth), true, Some(report))
            .verified
        {
            return Err(invalid("TIFF output sRGB metadata verification failed"));
        }
    }
    Ok(())
}

pub(crate) fn convert(
    source: &Path,
    destination: &Path,
    scratch: &Path,
    journal: &Path,
    helper: &Path,
    tools: &Tools<'_>,
    expected: &SourceIdentity,
    encoding: &PngEncoding,
    assume: bool,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<TiffStage> {
    if ![
        source,
        destination,
        scratch,
        journal,
        helper,
        tools.encoder,
        tools.decoder,
        tools.inspector,
    ]
    .iter()
    .all(|p| p.is_absolute())
        || timeout.is_zero()
    {
        return Err(invalid("Invalid TIFF conversion request"));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if &snapshot.identity != expected {
        return Err(invalid("TIFF source changed since acceptance"));
    }
    let reference = crate::tiff_reference::read(
        source,
        expected,
        helper,
        assume,
        cancel,
        remaining(deadline)?,
    )?;
    if reference.ycbcr && reference.icc.is_some() && encoding.encoder().distance == 0.0 {
        return Err(io::Error::new(io::ErrorKind::Unsupported,
            "Pixel-lossless TIFF conversion requires preserving its original color profile"));
    }
    if crate::mixed_output_plan::tiff_source_depth(source) != Some(reference.depth) {
        return Err(invalid(
            "TIFF precision could not be safely identified for output naming",
        ));
    }
    if matches!(encoding.encoder().output_bit_depth,crate::encoder_arguments::OutputBitDepth::Bits(bits) if bits!=reference.depth)
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "TIFF output depth must match source",
        ));
    }
    let mut png = Bounded(Vec::new());
    {
        let mut info = png::Info::with_size(reference.width, reference.height);
        info.color_type = if reference.alpha {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        };
        info.bit_depth = if reference.depth == 16 {
            png::BitDepth::Sixteen
        } else {
            png::BitDepth::Eight
        };
        info.icc_profile = reference.icc.as_deref().map(Cow::Borrowed);
        let mut enc = png::Encoder::with_info(&mut png, info).map_err(io::Error::other)?;
        if reference.icc.is_none() {
            enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        }
        enc.write_header()
            .map_err(io::Error::other)?
            .write_image_data(reference.pixels())
            .map_err(io::Error::other)?;
    }
    let intermediate = StagedOutput::create(scratch, journal)?;
    crate::batch_staging::track_unfinished_intermediate(&intermediate)?;
    let mut writer = intermediate.begin_stream(PNG_LIMIT as u64, cancel)?;
    writer.write_chunk(&png.0, cancel)?;
    writer.finish(cancel)?;
    let verified_input = intermediate.capture_after_encoding(cancel)?;
    crate::batch_staging::track_file(intermediate.path(), verified_input.identity())?;
    let input_identity = verified_input.identity().clone();
    let input_snapshot = SourceSnapshot::capture(intermediate.path(), cancel)?;
    if input_snapshot.identity != input_identity {
        return Err(invalid("TIFF intermediate changed"));
    }
    let input_pin = input_snapshot.pin_read_only(cancel)?;
    // JPEG-compressed YCbCr TIFF may carry an arbitrary RGB ICC profile.
    // Color-manage decoded RGB into the bundled sRGB profile before encoding;
    // retain the source as protected because its original ICC and metadata
    // are not reproduced byte-for-byte in the output.
    let normalized = if reference.ycbcr && reference.icc.is_some() {
        let bin = helper.parent().ok_or_else(|| invalid("Missing TIFF helper directory"))?;
        let magick = bin.join("imagemagick/magick.exe");
        let profile = bin.join("imagemagick/sRGB.icc");
        let args = [
            "-limit".into(), "thread".into(), "1".into(),
            "-limit".into(), "memory".into(), "1GiB".into(),
            "-limit".into(), "map".into(), "0".into(),
            "-limit".into(), "disk".into(), "0".into(),
            "-regard-warnings".into(), "PNG:-".into(), "-profile".into(), profile.into_os_string(),
            "-strip".into(), "-colorspace".into(), "sRGB".into(),
            "-depth".into(), "8".into(), "PNG:-".into(),
        ];
        let (png, stderr) = crate::process_runner::run_raster_binary_limited(
            &magick, &args, cancel, remaining(deadline)?, PNG_LIMIT,
            1024 * 1024 * 1024, Some(File::open(intermediate.path())?),
        ).map_err(io::Error::other)?;
        if !stderr.trim().is_empty() {
            return Err(invalid("TIFF color profile conversion produced a warning"));
        }
        Some(png)
    } else { None };
    let output_dir = destination
        .parent()
        .ok_or_else(|| invalid("Missing output directory"))?;
    let stage = crate::batch_staging::create_jxl(output_dir, journal)?;
    let args = crate::encoder_arguments::encoder_arguments(
        if normalized.is_some() { Path::new("-") } else { intermediate.path() },
        Path::new("-"),
        encoding.encoder(),
        encoding.threads(),
        false,
    )
    .into_iter()
    .map(Into::into)
    .collect::<Vec<_>>();
    if let Some(png) = normalized.as_ref() {
        crate::stage_process::encode_from_png(tools.encoder, &args, png, &stage,
            160 * 1024 * 1024, cancel, remaining(deadline)?).map_err(io::Error::other)?;
    } else {
        crate::stage_process::run_to_stage(tools.encoder, &args, &stage,
            160 * 1024 * 1024, cancel, remaining(deadline)?).map_err(io::Error::other)?;
    }
    let verified = stage.capture_after_encoding(cancel)?;
    let mut decode_args = vec![
        stage.path().as_os_str().into(),
        "-".into(),
        "--output_format=png".into(),
        format!("--bits_per_sample={}", reference.depth).into(),
        "--num_threads=1".into(),
    ];
    let icc_scratch = if reference.icc.is_some() && normalized.is_none() {
        let directory = crate::restricted_scratch::RestrictedScratch::create(scratch)?;
        let mut arg = OsString::from("--orig_icc_out=");
        arg.push(directory.path.join("original.icc"));
        decode_args.push(arg);
        Some(directory)
    } else {
        None
    };
    let decoded = crate::process_runner::run_png_verification_binary(
        tools.decoder,
        &decode_args,
        cancel,
        remaining(deadline)?,
        PNG_LIMIT,
    )
    .map_err(io::Error::other)?;
    if let (Some(directory), Some(icc)) = (icc_scratch, &reference.icc) {
        verify_profile(
            directory,
            icc,
            &[expected.clone(), verified.identity().clone()],
            cancel,
        )?;
    }
    if let Some(png) = normalized.as_ref() {
        crate::png_samples::compare_encoded(png, &decoded, crate::png_samples::Comparison {
            exact_color: encoding.encoder().distance == 0.0,
            exact_alpha: true,
            keep_invisible: true,
        }, cancel)?;
        reference.assert_unchanged(cancel)?;
    } else {
        reference.verify_png(&decoded, encoding.encoder().distance == 0.0, cancel)?;
    }
    let report = crate::process_runner::run_tool(
        tools.inspector,
        &["-v".into(), stage.path().as_os_str().into()],
        cancel,
        remaining(deadline)?,
    )
    .map_err(io::Error::other)?;
    verify_report_with_normalization(&reference, &format!("{}\n{}", report.stdout, report.stderr), normalized.is_some())?;
    verified.assert_unchanged(cancel)?;
    input_pin.assert_unchanged(cancel)?;
    snapshot.assert_unchanged(cancel)?;
    reference.assert_unchanged(cancel)?;
    drop(input_pin);
    drop(verified_input);
    drop(input_snapshot);
    crate::iff_preview_cleanup::candidate(&intermediate, &input_identity)?;
    Ok(TiffStage {
        stage,
        verified,
        source_path: source.to_owned(),
        snapshot,
        depth: reference.depth,
        lossy: encoding.encoder().distance > 0.0 || normalized.is_some(),
        has_icc: reference.icc.is_some(),
        has_ancillary: reference.ancillary || normalized.is_some(),
        color_normalized: normalized.is_some(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tiff::{
        encoder::{colortype, TiffEncoder},
        tags::{ExtraSamples, Tag},
    };
    #[test]
    fn explicitly_supplied_tiff_converts_without_changing_source() {
        let Some(source) = std::env::var_os("JXLBC_TIFF_REGRESSION_SOURCE").map(PathBuf::from) else { return; };
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let helper = bin.join("tiff_reference.exe");
        let root = std::env::temp_dir().join(format!("tiff-reported-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let cancel = AtomicBool::new(false);
        let original = SourceSnapshot::capture(&source, &cancel).unwrap();
        assert!(crate::tiff_reference::needs_color_normalization(&source).unwrap());
        let mut settings = PngEncoding::default().encoder().clone();
        settings.distance = 1.0;
        settings.math_mode = "vardct".into();
        settings.force_vardct = true;
        let encoding = PngEncoding::new(settings, 1).unwrap();
        let stage = convert(&source, &root.join("result.jxl"), &root, &root.join("journal"), &helper,
            &Tools { encoder: &bin.join("cjxl.exe"), decoder: &bin.join("djxl.exe"), inspector: &bin.join("jxlinfo.exe") },
            &original.identity, &encoding, true, Duration::from_secs(600), &cancel).unwrap();
        assert!(stage.stage.path().is_file());
        assert!(stage.has_icc && stage.has_ancillary);
        assert!(stage.color_normalized && stage.lossy);
        original.assert_unchanged(&cancel).unwrap();
        drop(stage);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn jpeg_tiff_icc_normalization_is_protected_and_not_source_lossless() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let helper = bin.join("tiff_reference.exe");
        let magick = bin.join("imagemagick/magick.exe");
        let profile = bin.join("imagemagick/sRGB.icc");
        assert!(helper.is_file() && magick.is_file() && profile.is_file());
        let root = std::env::temp_dir().join(format!("tiff-normalized-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.tif");
        assert!(std::process::Command::new(&magick)
            .args(["-size", "32x24", "gradient:red-blue", "-colorspace", "YCbCr", "-profile"]).arg(&profile)
            .args(["-sampling-factor", "1x1", "-compress", "jpeg"])
            .arg(&source).status().unwrap().success());
        let cancel = AtomicBool::new(false);
        let original = SourceSnapshot::capture(&source, &cancel).unwrap();
        assert!(crate::tiff_reference::needs_color_normalization(&source).unwrap());
        let tools = Tools { encoder: &bin.join("cjxl.exe"), decoder: &bin.join("djxl.exe"), inspector: &bin.join("jxlinfo.exe") };
        let make_encoding = |distance| {
            let mut settings = PngEncoding::default().encoder().clone();
            settings.distance = distance;
            if distance > 0.0 { settings.math_mode = "vardct".into(); settings.force_vardct = true; }
            PngEncoding::new(settings, 1).unwrap()
        };
        let stage = convert(&source, &root.join("result.jxl"), &root, &root.join("journal"), &helper,
            &tools, &original.identity, &make_encoding(1.0), true, Duration::from_secs(60), &cancel).unwrap();
        assert!(stage.color_normalized && stage.lossy && stage.has_ancillary);
        drop(stage);
        let err = match convert(&source, &root.join("lossless.jxl"), &root, &root.join("journal"), &helper,
            &tools, &original.identity, &make_encoding(0.0), true, Duration::from_secs(60), &cancel) {
                Ok(_) => panic!("normalization incorrectly accepted as source-lossless"), Err(e) => e
        };
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        original.assert_unchanged(&cancel).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_tiff_is_verified_in_both_modes_without_changing_source() {
        let helper = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("tiff_reference.exe");
        assert!(helper.is_file(), "build tiff_reference first");
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (encoder, decoder, inspector) = (
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        let root = std::env::temp_dir().join(format!("tiff-conversion-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let cancel = AtomicBool::new(false);
        let icc = fs::read(bin.join("imagemagick/sRGB.icc")).unwrap();
        for (depth, alpha, profile) in [
            (8, false, false),
            (16, true, false),
            (8, true, true),
            (16, false, true),
        ] {
            let source = root.join(format!("{depth}-{alpha}-{profile}.tif"));
            {
                let mut file = fs::File::create(&source).unwrap();
                let mut t = TiffEncoder::new(&mut file).unwrap();
                if depth == 8 {
                    let mut image = t.new_image::<colortype::RGB8>(2, 1).unwrap();
                    image
                        .encoder()
                        .write_tag(Tag::Software, "TIFF fixture")
                        .unwrap();
                    if profile {
                        image
                            .encoder()
                            .write_tag(Tag::IccProfile, icc.as_slice())
                            .unwrap();
                    }
                    if alpha {
                        image
                            .extra_samples(&[ExtraSamples::UnassociatedAlpha])
                            .unwrap();
                    }
                    image
                        .write_data(if alpha {
                            &[1u8, 20, 30, 80, 40, 50, 60, 220]
                        } else {
                            &[1u8, 20, 30, 40, 50, 60]
                        })
                        .unwrap();
                } else {
                    let mut image = t.new_image::<colortype::RGB16>(2, 1).unwrap();
                    image
                        .encoder()
                        .write_tag(Tag::Software, "TIFF fixture")
                        .unwrap();
                    if profile {
                        image
                            .encoder()
                            .write_tag(Tag::IccProfile, icc.as_slice())
                            .unwrap();
                    }
                    if alpha {
                        image
                            .extra_samples(&[ExtraSamples::UnassociatedAlpha])
                            .unwrap();
                    }
                    image
                        .write_data(if alpha {
                            &[1u16, 2000, 3000, 8000, 4000, 5000, 6000, 60000]
                        } else {
                            &[1u16, 2000, 3000, 4000, 5000, 6000]
                        })
                        .unwrap();
                }
            }
            let before = fs::read(&source).unwrap();
            let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
            for distance in [0.0, 1.0] {
                let mut settings = PngEncoding::default().encoder().clone();
                settings.distance = distance;
                if distance > 0.0 {
                    settings.math_mode = "vardct".into();
                    settings.force_vardct = true;
                }
                let encoding = PngEncoding::new(settings, 1).unwrap();
                let destination = root.join(format!("{depth}-{alpha}-{profile}-{distance}.jxl"));
                let stage = convert(
                    &source,
                    &destination,
                    &root,
                    &root.join("journal"),
                    &helper,
                    &Tools {
                        encoder: &encoder,
                        decoder: &decoder,
                        inspector: &inspector,
                    },
                    &identity,
                    &encoding,
                    !profile,
                    Duration::from_secs(30),
                    &cancel,
                )
                .unwrap();
                assert!(stage.stage.path().is_file());
                assert_eq!(stage.has_icc, profile);
                assert!(stage.has_ancillary);
                drop(stage);
                assert_eq!(fs::read(&source).unwrap(), before);
            }
        }
        fs::remove_dir_all(root).unwrap();
    }
}
