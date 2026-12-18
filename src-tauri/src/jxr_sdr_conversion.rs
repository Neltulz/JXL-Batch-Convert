//! Private lossless, opaque 8-bit untagged JPEG XR conversion.
//! The resulting receipt never grants original-file action authority.
use crate::{
    output_transaction::{StageWriter, StagedOutput, VerifiedStage},
    source_identity::{ReadPin, SourceSnapshot},
};
use serde::Deserialize;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

const INPUT_LIMIT: usize = 40 * 1024 * 1024;
const OUTPUT_LIMIT: u64 = 40 * 1024 * 1024;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Metadata {
    width: u32,
    height: u32,
    source_width: u32,
    source_height: u32,
    color_mode: String,
}
pub struct Tools<'a> {
    pub helper: &'a Path,
    pub encoder: &'a Path,
    pub decoder: &'a Path,
    pub inspector: &'a Path,
}
#[derive(Debug, Clone, Copy)]
pub struct JxrEncoding {
    distance: f64,
    effort: u8,
    modular: bool,
}
impl JxrEncoding {
    pub(crate) fn pixel_lossless(self) -> Self { Self { distance: 0.0, modular: true, ..self } }
    pub fn validate(settings: &crate::pixel_conversion::PngEncoding) -> io::Result<Self> {
        use crate::encoder_arguments::OutputBitDepth;
        let v = settings.encoder();
        if !v.distance.is_finite()
            || !(0.0..=5.0).contains(&v.distance)
            || !(1..=9).contains(&v.effort)
            || settings.threads() != 1
            || !matches!(v.output_bit_depth, OutputBitDepth::Auto)
            || v.progressive
            || v.noise
            || v.faster_decoding != 0
            || v.alpha_distance != 0.0
            || v.group_order != "auto"
            || v.buffering != "auto"
            || !((v.math_mode == "modular" && !v.force_vardct)
                || (v.math_mode == "vardct" && v.force_vardct && v.distance > 0.0))
        {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "JPEG XR requires distance 0–5, effort 1–9, auto depth, one thread, and supported encoding controls"));
        }
        Ok(Self {
            distance: v.distance,
            effort: v.effort,
            modular: v.math_mode == "modular",
        })
    }
    pub fn distance(self) -> f64 {
        self.distance
    }
    pub fn effort(self) -> u8 {
        self.effort
    }
    pub fn lossless(self) -> bool {
        self.distance == 0.0
    }
}
pub struct VerifiedJxr {
    stage: StagedOutput,
    verified: VerifiedStage,
    source: SourceSnapshot,
    source_pin: ReadPin,
    _stage_pin: ReadPin,
    encoding: JxrEncoding,
    embedded_icc: bool,
}
impl crate::near_comparison::Candidate for VerifiedJxr {
    fn bytes(&self) -> u64 { self.verified.identity().size }
    fn discard_candidate(self) -> io::Result<()> {
        let Self { stage, verified, _stage_pin, .. } = self;
        drop(_stage_pin);
        crate::near_comparison::discard(stage, verified)
    }
}
impl VerifiedJxr {
    pub(crate) async fn for_publication(self, cancel: &AtomicBool) -> io::Result<Self> {
        let Self {stage, verified, source, source_pin, _stage_pin, encoding, embedded_icc} = self;
        drop((source_pin, _stage_pin));
        let (stage, verified, source) = crate::publication_phase::Detached::new(stage, verified, source).resume(cancel).await?;
        let source_pin = source.pin_read_only(cancel)?;
        let stage_snapshot = SourceSnapshot::capture_output(stage.path(), cancel)?;
        if !crate::source_identity::same_verified_output(&stage_snapshot.identity, verified.identity()) {
            return Err(io::Error::other("JXL stage changed before it could be pinned"));
        }
        let _stage_pin = stage_snapshot.pin_read_only(cancel)?;
        Ok(Self {stage, verified, source, source_pin, _stage_pin, encoding, embedded_icc})
    }

    pub(crate) fn into_commit_parts(
        self,
    ) -> (
        (StagedOutput, VerifiedStage, PathBuf, SourceSnapshot),
        ReadPin,
        JxrEncoding,
        bool,
    ) {
        let path = self.source.path().to_owned();
        (
            (self.stage, self.verified, path, self.source),
            self.source_pin,
            self.encoding,
            self.embedded_icc,
        )
    }
}
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn tool_error(error: crate::process_runner::ToolError) -> io::Error {
    match error {
        crate::process_runner::ToolError::Cancelled => {
            io::Error::new(io::ErrorKind::Interrupted, "JPEG XR conversion cancelled")
        }
        crate::process_runner::ToolError::TimedOut => {
            io::Error::new(io::ErrorKind::TimedOut, "JPEG XR conversion timed out")
        }
        other => io::Error::other(other),
    }
}
fn helper_error(error: crate::process_runner::ToolError) -> io::Error {
    if let crate::process_runner::ToolError::Failed { stderr, .. } = &error {
        if [
            "Unsupported SDR pixel format",
            "Full decode supports only bounded opaque SDR images",
            "Full decode does not support embedded color profiles",
            "orientation",
            "Multiframe unsupported",
            "Ambiguous JPEG XR",
        ]
        .iter()
        .any(|message| stderr.contains(message))
        {
            return io::Error::new(
                io::ErrorKind::Unsupported,
                "JPEG XR color, alpha, dimensions, or layout requires review",
            );
        }
    }
    tool_error(error)
}
fn verify_report(report: &str, width: u32, height: u32) -> io::Result<()> {
    let mut headers = report
        .lines()
        .filter(|line| line.trim_start().starts_with("JPEG XL image,"));
    let header = headers
        .next()
        .ok_or_else(|| invalid("Missing JPEG XL metadata"))?;
    if headers.next().is_some()
        || !header
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .any(|v| v == format!("{width}x{height}"))
        || !header
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .any(|v| v == "8-bit")
    {
        return Err(invalid("JPEG XL dimensions or precision differ"));
    }
    let animations: Vec<_> = report
        .lines()
        .filter_map(|line| line.trim().strip_prefix("Have animation:"))
        .map(str::trim)
        .collect();
    if animations != ["0"] {
        return Err(invalid("JPEG XL frame count is ambiguous"));
    }
    let orientations: Vec<_> = report
        .lines()
        .filter_map(|line| line.trim().strip_prefix("Orientation:"))
        .map(str::trim)
        .collect();
    if !orientations.is_empty()
        && (orientations.len() != 1 || !matches!(orientations[0], "1" | "1 (Normal)"))
    {
        return Err(invalid("JPEG XL orientation differs or is ambiguous"));
    }
    Ok(())
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "JPEG XR conversion timed out"))
}
fn pixels(data: &[u8], width: u32, height: u32) -> io::Result<Vec<u8>> {
    pixels_with_icc(data, width, height, None, true)
}
fn pixels_with_icc(
    data: &[u8],
    width: u32,
    height: u32,
    expected_icc: Option<&[u8]>,
    exact_profile: bool,
) -> io::Result<Vec<u8>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_limits(png::Limits { bytes: INPUT_LIMIT });
    let mut reader = decoder.read_info().map_err(io::Error::other)?;
    let info = reader.info();
    let channels = match info.color_type {
        png::ColorType::Rgb => 3usize,
        png::ColorType::Rgba => 4usize,
        _ => return Err(invalid("Unsupported JPEG XR PNG channels")),
    };
    if info.width != width
        || info.height != height
        || info.bit_depth != png::BitDepth::Eight
        || (exact_profile && info.icc_profile.as_deref() != expected_icc)
        || reader.output_buffer_size() != width as usize * height as usize * channels
    {
        return Err(invalid("Unsupported JPEG XR PNG intermediate"));
    }
    let mut output = vec![0; reader.output_buffer_size()];
    reader.next_frame(&mut output).map_err(io::Error::other)?;
    if channels == 3 {
        return Ok(output
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect());
    }
    if output.chunks_exact(4).any(|p| p[3] != 255) {
        return Err(invalid("JPEG XR alpha is unsupported"));
    }
    Ok(output)
}
struct Sink<'a> {
    writer: &'a mut StageWriter,
    cancel: &'a AtomicBool,
}
impl Write for Sink<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writer.write_chunk(bytes, self.cancel)?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
/// Explicit sRGB assumption is mandatory. Lossless output is checked pixel-for-pixel.
pub fn convert(
    source: &Path,
    destination_dir: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    assume_srgb: bool,
    encoding: JxrEncoding,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<VerifiedJxr> {
    convert_mode(
        source,
        destination_dir,
        scratch,
        tools,
        assume_srgb,
        false,
        encoding,
        cancel,
        timeout,
    )
}
pub(crate) fn convert_profiled(
    source: &Path,
    destination_dir: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    encoding: JxrEncoding,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<VerifiedJxr> {
    convert_mode(
        source,
        destination_dir,
        scratch,
        tools,
        false,
        true,
        encoding,
        cancel,
        timeout,
    )
}
fn convert_mode(
    source: &Path,
    destination_dir: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    assume_srgb: bool,
    embedded_icc: bool,
    encoding: JxrEncoding,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<VerifiedJxr> {
    if (!assume_srgb && !embedded_icc)
        || timeout.is_zero()
        || timeout > Duration::from_secs(120)
        || ![
            source,
            destination_dir,
            scratch,
            tools.helper,
            tools.encoder,
            tools.decoder,
            tools.inspector,
        ]
        .iter()
        .all(|p| p.is_absolute())
        || source
            .extension()
            .and_then(|s| s.to_str())
            .is_none_or(|s| !matches!(s.to_ascii_lowercase().as_str(), "jxr" | "wdp" | "hdp"))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Explicit sRGB and valid JPEG XR paths required",
        ));
    }
    let _root = crate::output_commit::journal_io::LockedDirectory::open(scratch)?;
    let _dest = crate::output_commit::journal_io::LockedDirectory::open(destination_dir)?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    let _quota = loop {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "JPEG XR conversion cancelled",
            ));
        }
        match crate::iff_preview_quota::acquire(scratch) {
            Ok(permit) => break permit,
            Err(error) if matches!(error.raw_os_error(), Some(32 | 33)) => {
                std::thread::sleep(remaining(deadline)?.min(Duration::from_millis(25)));
            }
            Err(error) => return Err(error),
        }
    };
    let scratch = _quota.path();
    let needed = crate::resource_estimate::JobResources {
        memory_bytes: 1536 * 1024 * 1024,
        temporary_bytes: INPUT_LIMIT as u64,
        output_bytes: OUTPUT_LIMIT,
    };
    let none = crate::resource_estimate::JobResources {
        memory_bytes: 0,
        temporary_bytes: 0,
        output_bytes: 0,
    };
    crate::resource_monitor::probe_resources(
        destination_dir,
        scratch,
        needed,
        none,
        crate::resource_monitor::ResourceReserves::default(),
    )?;
    crate::resource_monitor::probe_resources(
        scratch,
        scratch,
        needed,
        none,
        crate::resource_monitor::ResourceReserves::default(),
    )?;
    if std::fs::metadata(source)?.len() > 64 * 1024 * 1024 {
        return Err(invalid("JPEG XR exceeds source limit"));
    }
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if snapshot.identity.size > 64 * 1024 * 1024 {
        return Err(invalid("JPEG XR exceeds source limit"));
    }
    let source_pin = snapshot.pin_read_only(cancel)?;
    let (meta, reference, tagged, expected_icc) = if embedded_icc {
        let decoded =
            crate::jxr_icc_protocol::decode(source, tools.helper, cancel, remaining(deadline)?)?;
        (
            Metadata {
                width: decoded.width,
                height: decoded.height,
                source_width: decoded.width,
                source_height: decoded.height,
                color_mode: "embedded-icc".into(),
            },
            decoded.pixels,
            decoded.png,
            Some(decoded.icc),
        )
    } else {
        let mut png = Vec::new();
        let metadata = crate::stage_process::run_to_sink_limited(
            tools.helper,
            &[source.as_os_str().into(), "--full-srgb".into()],
            &mut png,
            INPUT_LIMIT as u64,
            cancel,
            remaining(deadline)?,
            512 * 1024 * 1024,
        )
        .map_err(helper_error)?;
        let meta: Metadata = serde_json::from_str(metadata.trim())
            .map_err(|_| invalid("Invalid JPEG XR metadata"))?;
        if meta.width == 0
            || meta.height == 0
            || u64::from(meta.width) * u64::from(meta.height) > 8_388_608
            || meta.width != meta.source_width
            || meta.height != meta.source_height
            || meta.color_mode != "assumed-srgb"
        {
            return Err(invalid("JPEG XR layout or color is unsupported"));
        }
        let reference = pixels(&png, meta.width, meta.height)?;
        let mut tagged = Vec::new();
        {
            let mut writer = png::Encoder::new(&mut tagged, meta.width, meta.height);
            writer.set_color(png::ColorType::Rgba);
            writer.set_depth(png::BitDepth::Eight);
            writer.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            writer
                .write_header()
                .map_err(io::Error::other)?
                .write_image_data(&reference)
                .map_err(io::Error::other)?;
        }
        (meta, reference, tagged, None)
    };
    if tagged.len() > INPUT_LIMIT {
        return Err(invalid("JPEG XR intermediate exceeds limit"));
    }
    source_pin.assert_unchanged(cancel)?;
    let input = StagedOutput::create(
        scratch,
        &scratch.join(format!("jxr-input-journal-{}", uuid::Uuid::new_v4())),
    )?;
    crate::batch_staging::track_unfinished_intermediate(&input)?;
    let mut input_writer = input.begin_stream(INPUT_LIMIT as u64, cancel)?;
    for chunk in tagged.chunks(1024 * 1024) {
        input_writer.write_chunk(chunk, cancel)?;
    }
    input_writer.finish(cancel)?;
    let input_verified = input.capture_after_encoding(cancel)?;
    crate::batch_staging::track_intermediate(&input, &input_verified)?;
    use sha2::{Digest, Sha256};
    if input_verified.identity().sha256 != format!("{:x}", Sha256::digest(&tagged)) {
        return Err(invalid("JPEG XR intermediate content changed"));
    }
    let input_snapshot = SourceSnapshot::capture(input.path(), cancel)?;
    if input_snapshot.identity != *input_verified.identity() {
        return Err(invalid("JPEG XR intermediate changed"));
    }
    let input_pin = input_snapshot.pin_read_only(cancel)?;
    let stage = crate::batch_staging::create_jxl(
        destination_dir,
        &scratch.join(format!("jxr-output-journal-{}", uuid::Uuid::new_v4())),
    )?;
    let args = [
        input.path().as_os_str().into(),
        "-".into(),
        "-d".into(),
        encoding.distance.to_string().into(),
        "-e".into(),
        encoding.effort.to_string().into(),
        "-m".into(),
        if encoding.modular {
            "1".into()
        } else {
            "0".into()
        },
        "--num_threads=1".into(),
        "--keep_invisible=1".into(),
    ];
    let mut writer = stage.begin_stream(OUTPUT_LIMIT, cancel)?;
    crate::stage_process::run_to_sink_limited(
        tools.encoder,
        &args,
        &mut Sink {
            writer: &mut writer,
            cancel,
        },
        OUTPUT_LIMIT,
        cancel,
        remaining(deadline)?,
        768 * 1024 * 1024,
    )
    .map_err(tool_error)?;
    writer.finish(cancel)?;
    let verified = stage.capture_after_encoding(cancel)?;
    let stage_snapshot = SourceSnapshot::capture(stage.path(), cancel)?;
    if stage_snapshot.identity != *verified.identity() {
        return Err(invalid("JPEG XL stage changed"));
    }
    let stage_pin = stage_snapshot.pin_read_only(cancel)?;
    if !embedded_icc {
        crate::iff_output::inspect_jxl(
            stage.path(),
            tools.inspector,
            crate::iff_inspection::IffColor::Srgb,
            cancel,
            remaining(deadline)?,
        )?;
    }
    let report = crate::process_runner::run_tool(
        tools.inspector,
        &["-v".into(), stage.path().as_os_str().into()],
        cancel,
        remaining(deadline)?,
    )
    .map_err(tool_error)?;
    verify_report(
        &format!("{}\n{}", report.stdout, report.stderr),
        meta.width,
        meta.height,
    )?;
    let mut decoded = Vec::new();
    let mut icc_scratch = if embedded_icc {
        Some(
            crate::restricted_scratch::RestrictedScratch::create(scratch)
                .map_err(|e| io::Error::other(format!("ICC scratch: {e}")))?,
        )
    } else {
        None
    };
    let mut decoder_args = vec![
        stage.path().as_os_str().into(),
        "-".into(),
        "--output_format=png".into(),
        "--bits_per_sample=8".into(),
        "--num_threads=1".into(),
    ];
    if !embedded_icc {
        decoder_args.push("--color_space=RGB_D65_SRG_Rel_SRG".into());
    } else if let Some(directory) = &icc_scratch {
        let mut arg = std::ffi::OsString::from("--orig_icc_out=");
        arg.push(directory.path.join("original.icc"));
        decoder_args.push(arg);
    }
    crate::stage_process::run_to_sink_limited(
        tools.decoder,
        &decoder_args,
        &mut decoded,
        INPUT_LIMIT as u64,
        cancel,
        remaining(deadline)?,
        768 * 1024 * 1024,
    )
    .map_err(tool_error)?;
    if let Some(mut directory) = icc_scratch.take() {
        use std::io::Read;
        let path = directory.path.join("original.icc");
        let profile_snapshot = SourceSnapshot::capture(&path, cancel)
            .map_err(|e| io::Error::other(format!("ICC capture: {e}")))?;
        if profile_snapshot.identity.size > 1024 * 1024 {
            return Err(invalid("Decoded ICC exceeds limit"));
        }
        let pin = profile_snapshot
            .pin_read_only(cancel)
            .map_err(|e| io::Error::other(format!("ICC pin: {e}")))?;
        let mut profile = Vec::new();
        std::fs::File::open(&path)?
            .take(1024 * 1024 + 1)
            .read_to_end(&mut profile)?;
        pin.assert_unchanged(cancel)?;
        if Some(profile.as_slice()) != expected_icc.as_deref() {
            return Err(invalid("JPEG XL original ICC differs"));
        }
        drop(pin);
        directory
            .register(&path, &profile_snapshot.identity)
            .map_err(|e| io::Error::other(format!("ICC register: {e}")))?;
        drop(profile_snapshot);
        directory
            .seal()
            .map_err(|e| io::Error::other(format!("ICC seal: {e}")))?;
        directory
            .cleanup(&[snapshot.identity.clone(), stage_snapshot.identity.clone()])
            .map_err(|e| io::Error::other(format!("ICC cleanup: {e}")))?;
    }
    let verified_pixels = pixels_with_icc(
        &decoded,
        meta.width,
        meta.height,
        expected_icc.as_deref(),
        !embedded_icc || encoding.lossless(),
    )?;
    if encoding.lossless() && verified_pixels != reference {
        return Err(invalid("JPEG XL decoded pixels differ from JPEG XR"));
    }
    stage_pin.assert_unchanged(cancel)?;
    input_pin.assert_unchanged(cancel)?;
    source_pin.assert_unchanged(cancel)?;
    let identity = input_snapshot.identity.clone();
    drop(input_pin);
    drop(input_snapshot);
    drop(input_verified);
    crate::iff_preview_cleanup::candidate(&input, &identity)?;
    Ok(VerifiedJxr {
        stage,
        verified,
        source: snapshot,
        source_pin,
        _stage_pin: stage_pin,
        encoding,
        embedded_icc,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_icc_sdr_converts_lossless_and_lossy_with_exact_profile_and_keeps_source() {
        let root = std::env::temp_dir().join(format!("jxl-jxr-icc-stage-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (helper, encoder, decoder, inspector) = (
            bin.join("jxr-icc.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        assert!(
            helper.is_file(),
            "Run node scripts/build-jxr-icc.mjs before this test"
        );
        let source = root.join("source.jxr");
        let original = include_bytes!("../../tests/fixtures/jxr/profile8.jxr");
        std::fs::write(&source, original).unwrap();
        let cancel = AtomicBool::new(false);
        for (distance, modular) in [(0.0, true), (1.5, false)] {
            let converted = convert_profiled(
                &source,
                &root,
                &root,
                Tools {
                    helper: &helper,
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector,
                },
                JxrEncoding {
                    distance,
                    effort: 4,
                    modular,
                },
                &cancel,
                Duration::from_secs(30),
            )
            .unwrap();
            let destination = root.join(if distance == 0.0 {
                "lossless.jxl"
            } else {
                "lossy.jxl"
            });
            let receipt =
                crate::output_commit::commit_jxr_sdr(converted, &source, &destination, &cancel)
                    .unwrap();
            let evidence = crate::output_commit::review_intent(&receipt.intent_path)
                .unwrap()
                .intent
                .encoding_evidence;
            assert_eq!(
                evidence,
                Some(if distance == 0.0 {
                    crate::output_commit::EncodingEvidence::JxrOpaqueIcc8Lossless
                } else {
                    crate::output_commit::EncodingEvidence::JxrOpaqueIcc8Lossy
                })
            );
            assert_eq!(std::fs::read(&source).unwrap(), original);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn realistic_large_sdr_converts_and_over_limit_is_rejected() {
        assert!(INPUT_LIMIT as u64 + OUTPUT_LIMIT < crate::iff_preview_quota::RESERVATION);
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let bin = project.join("bin");
        let (helper, encoder, decoder, inspector) = (
            bin.join("jxr-preview.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        let root = std::env::temp_dir().join(format!("jxl-large-jxr-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("large.jxr");
        let too_large = root.join("over-limit.jxr");
        let cancel = AtomicBool::new(false);
        std::fs::write(
            &source,
            include_bytes!("../../tests/fixtures/jxr/large-sdr.jxr"),
        )
        .unwrap();
        std::fs::write(
            &too_large,
            include_bytes!("../../tests/fixtures/jxr/over-limit-sdr.jxr"),
        )
        .unwrap();
        let before = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let over_before = SourceSnapshot::capture(&too_large, &cancel)
            .unwrap()
            .identity;
        let tools = || Tools {
            helper: &helper,
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let encoding = JxrEncoding {
            distance: 0.0,
            effort: 4,
            modular: true,
        };
        assert!(convert(
            &too_large,
            &root,
            &root,
            tools(),
            true,
            encoding,
            &cancel,
            Duration::from_secs(120)
        )
        .is_err());
        let converted = convert(
            &source,
            &root,
            &root,
            tools(),
            true,
            encoding,
            &cancel,
            Duration::from_secs(120),
        )
        .unwrap();
        let output = root.join("large.jxl");
        crate::output_commit::commit_jxr_sdr(converted, &source, &output, &cancel).unwrap();
        assert!(output.is_file());
        assert_eq!(
            SourceSnapshot::capture(&source, &cancel).unwrap().identity,
            before
        );
        assert_eq!(
            SourceSnapshot::capture(&too_large, &cancel)
                .unwrap()
                .identity,
            over_before
        );
        let preview = crate::jxr_preview::render(&source, &helper, true, &cancel).unwrap();
        assert!(preview.width <= 192 && preview.height <= 192);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn encoding_validation_rejects_unsupported_effort_distance_and_threads() {
        let mut settings: crate::encoder_arguments::EncoderSettings = serde_json::from_value(
            serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap(),
        )
        .unwrap();
        settings.distance = 1.5;
        settings.effort = 5;
        settings.math_mode = "vardct".into();
        settings.force_vardct = true;
        let valid = crate::pixel_conversion::PngEncoding::new(settings.clone(), 1).unwrap();
        assert!(!JxrEncoding::validate(&valid).unwrap().lossless());
        assert!(JxrEncoding::validate(
            &crate::pixel_conversion::PngEncoding::new(settings.clone(), 2).unwrap()
        )
        .is_err());
        settings.distance = 6.0;
        assert!(JxrEncoding::validate(
            &crate::pixel_conversion::PngEncoding::new(settings.clone(), 1).unwrap()
        )
        .is_err());
        settings.distance = 1.5;
        settings.effort = 10;
        assert!(JxrEncoding::validate(
            &crate::pixel_conversion::PngEncoding::new(settings, 1).unwrap()
        )
        .is_err());
    }
    #[test]
    fn rejects_ambiguous_precision_dimensions_frame_count_and_orientation() {
        let report = "JPEG XL image, 4x2, 8-bit RGBA\nHave animation: 0\nOrientation: 1 (Normal)\n";
        assert!(verify_report(report, 4, 2).is_ok());
        for bad in [
            report.replace("8-bit", "16-bit"),
            report.replace("4x2", "2x4"),
            report.replace("animation: 0", "animation: 1"),
            report.replace("1 (Normal)", "6 (Right)"),
        ] {
            assert!(verify_report(&bad, 4, 2).is_err());
        }
    }
    #[test]
    fn real_sdr_is_verified_and_published_without_original_action_authority() {
        let root = std::env::temp_dir().join(format!("jxl-jxr-sdr-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (helper, encoder, decoder, inspector) = (
            bin.join("jxr-preview.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        let tools = || Tools {
            helper: &helper,
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let source = root.join("source.jxr");
        let original = include_bytes!("../../tests/fixtures/jxr/sdr8.jxr");
        std::fs::write(&source, original).unwrap();
        let cancel = AtomicBool::new(false);
        let encoding = JxrEncoding {
            distance: 0.0,
            effort: 4,
            modular: true,
        };
        let (full_png, _) = crate::process_runner::run_tool_binary_limited(
            &helper,
            &[source.as_os_str().into(), "--full-srgb".into()],
            &cancel,
            Duration::from_secs(30),
            8 * 1024 * 1024,
            256 * 1024 * 1024,
        )
        .unwrap();
        for (index, pixel) in pixels(&full_png, 4, 2).unwrap().chunks_exact(4).enumerate() {
            for channel in 0..3 {
                assert_eq!(pixel[channel], ((index * 3 + channel) * 17) as u8);
            }
            assert_eq!(pixel[3], 255);
        }
        assert!(convert(
            &source,
            &root,
            &root,
            tools(),
            false,
            encoding,
            &cancel,
            Duration::from_secs(30)
        )
        .is_err());
        assert!(convert(
            &source,
            &root,
            &root,
            tools(),
            true,
            encoding,
            &AtomicBool::new(true),
            Duration::from_secs(30)
        )
        .is_err());
        for (name, data) in [
            (
                "hdr",
                include_bytes!("../../tests/fixtures/jxr/hdr32.jxr").as_slice(),
            ),
            (
                "icc",
                include_bytes!("../../tests/fixtures/jxr/profile8.jxr").as_slice(),
            ),
        ] {
            let path = root.join(format!("{name}.jxr"));
            std::fs::write(&path, data).unwrap();
            assert!(convert(
                &path,
                &root,
                &root,
                tools(),
                true,
                encoding,
                &cancel,
                Duration::from_secs(30)
            )
            .is_err());
            assert_eq!(std::fs::read(&path).unwrap(), data);
        }
        let converted = convert(
            &source,
            &root,
            &root,
            tools(),
            true,
            encoding,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let destination = root.join("converted.jxl");
        let date_helper = bin.join("remove-original.exe");
        let receipt = crate::output_commit::commit_jxr_sdr_with_times(
            converted,
            &source,
            &destination,
            &cancel,
            Some(crate::output_times::TimestampPolicy {
                helper: &date_helper,
                creation: true,
                modified: true,
                timeout: Duration::from_secs(30),
            }),
        )
        .unwrap();
        assert_eq!(
            std::fs::metadata(&source).unwrap().modified().unwrap(),
            std::fs::metadata(&destination).unwrap().modified().unwrap()
        );
        assert_eq!(receipt.destination, destination);
        assert_eq!(
            crate::output_commit::review_intent(&receipt.intent_path)
                .unwrap()
                .intent
                .encoding_evidence,
            Some(crate::output_commit::EncodingEvidence::JxrOpaqueSrgb8Lossless)
        );
        assert_eq!(std::fs::read(&source).unwrap(), original);
        for (mode, modular) in [("modular", true), ("vardct", false)] {
            let encoding = JxrEncoding {
                distance: 1.5,
                effort: 5,
                modular,
            };
            let converted = convert(
                &source,
                &root,
                &root,
                tools(),
                true,
                encoding,
                &cancel,
                Duration::from_secs(30),
            )
            .unwrap();
            let receipt = crate::output_commit::commit_jxr_sdr(
                converted,
                &source,
                &root.join(format!("lossy-{mode}.jxl")),
                &cancel,
            )
            .unwrap();
            assert_eq!(
                crate::output_commit::review_intent(&receipt.intent_path)
                    .unwrap()
                    .intent
                    .encoding_evidence,
                Some(crate::output_commit::EncodingEvidence::JxrOpaqueSrgb8Lossy)
            );
            assert_eq!(std::fs::read(&source).unwrap(), original);
        }
        let collision = root.join("collision.jxl");
        std::fs::write(&collision, b"sentinel").unwrap();
        let converted = convert(
            &source,
            &root,
            &root,
            tools(),
            true,
            encoding,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        assert!(
            crate::output_commit::commit_jxr_sdr(converted, &source, &collision, &cancel).is_err()
        );
        assert_eq!(std::fs::read(&collision).unwrap(), b"sentinel");
        assert_eq!(std::fs::read(&source).unwrap(), original);
        std::fs::remove_dir_all(root).unwrap();
    }
}
