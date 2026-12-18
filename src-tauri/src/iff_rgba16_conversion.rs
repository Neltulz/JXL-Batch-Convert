//! Private narrow IFF RGBA16 lossless conversion evidence. No publication,
//! original action or IPC is exposed. Premultiplied alpha is rejected until its
//! association and exact sample preservation can be independently verified.
use crate::{
    iff_inspection::IffColor,
    iff_safe_preview::AlphaAssociation,
    output_transaction::{StagedOutput, VerifiedStage},
    source_identity::{ReadPin, SourceSnapshot},
};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
const LIMIT: usize = 16 * 1024 * 1024;
const STAGE_LIMIT: u64 = 64 * 1024 * 1024;

pub struct Tools<'a> {
    pub encoder: &'a Path,
    pub decoder: &'a Path,
    pub inspector: &'a Path,
}
pub struct VerifiedRgba16 {
    stage: StagedOutput,
    verified: VerifiedStage,
    source: SourceSnapshot,
    _source_pin: ReadPin,
    _stage_pin: ReadPin,
    color: IffColor,
}
impl VerifiedRgba16 {
    pub(crate) async fn for_publication(self, cancel: &AtomicBool) -> io::Result<Self> {
        let Self {stage, verified, source, _source_pin, _stage_pin, color} = self;
        drop((_source_pin, _stage_pin));
        let (stage, verified, source) = crate::publication_phase::Detached::new(stage, verified, source).resume(cancel).await?;
        let _source_pin = source.pin_read_only(cancel)?;
        let stage_snapshot = SourceSnapshot::capture_output(stage.path(), cancel)?;
        if !crate::source_identity::same_verified_output(&stage_snapshot.identity, verified.identity()) {
            return Err(io::Error::other("JXL stage changed before it could be pinned"));
        }
        let _stage_pin = stage_snapshot.pin_read_only(cancel)?;
        Ok(Self {stage, verified, source, _source_pin, _stage_pin, color})
    }

    pub(crate) fn into_commit_parts(
        self,
    ) -> (
        (
            StagedOutput,
            VerifiedStage,
            std::path::PathBuf,
            SourceSnapshot,
        ),
        ReadPin,
        IffColor,
    ) {
        let Self {
            stage,
            verified,
            source,
            _source_pin,
            _stage_pin,
            color,
        } = self;
        let source_path = source.path().to_owned();
        drop(_stage_pin);
        ((stage, verified, source_path, source), _source_pin, color)
    }
}
fn left(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "IFF RGBA16 conversion timed out"))
}
fn unsupported(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

fn compare_png(bytes: &[u8], width: u32, height: u32, expected: &[u8]) -> io::Result<()> {
    let mut reader =
        png::Decoder::new_with_limits(std::io::Cursor::new(bytes), png::Limits { bytes: LIMIT })
            .read_info()
            .map_err(io::Error::other)?;
    let info = reader.info();
    if info.width != width
        || info.height != height
        || info.color_type != png::ColorType::Rgba
        || info.bit_depth != png::BitDepth::Sixteen
        || reader.output_buffer_size() != expected.len()
        || expected.len() > LIMIT
    {
        return Err(io::Error::other(
            "Decoded RGBA16 geometry or precision changed",
        ));
    }
    let mut data = vec![0; expected.len()];
    reader.next_frame(&mut data).map_err(io::Error::other)?;
    if data != expected {
        return Err(io::Error::other("Decoded RGBA16 samples differ"));
    }
    Ok(())
}

fn verify_straight_alpha(report: &str) -> io::Result<()> {
    fn one<'a>(report: &'a str, key: &str) -> Option<&'a str> {
        let mut values = report.lines().filter_map(|line| {
            let (name, value) = line.trim().split_once(':')?;
            name.eq_ignore_ascii_case(key).then_some(value.trim())
        });
        let first = values.next()?;
        if values.next().is_some() {
            None
        } else {
            Some(first)
        }
    }
    let alpha_block = report
        .split_once("Extra channel 0:")
        .and_then(|(_, rest)| rest.split_once("Have preview:").map(|(block, _)| block))
        .unwrap_or("");
    let image_lines: Vec<_> = report
        .lines()
        .filter(|line| line.starts_with("JPEG XL image,"))
        .collect();
    if image_lines.len() != 1
        || report.matches("Extra channel 0:").count() != 1
        || !image_lines[0].contains("16-bit RGB+Alpha")
        || one(report, "Number of color channels") != Some("3")
        || one(report, "Number of extra channels") != Some("1")
        || one(alpha_block, "type") != Some("Alpha")
        || one(alpha_block, "bits per sample") != Some("16")
        || one(alpha_block, "alpha premultiplied").and_then(|s| s.split_whitespace().next())
            != Some("0")
        || one(report, "Have animation") != Some("0")
        || one(report, "Orientation").and_then(|s| s.split_whitespace().next()) != Some("1")
    {
        return Err(io::Error::other(
            "IFF RGBA16 precision or straight-alpha metadata was not verified",
        ));
    }
    Ok(())
}

/// On success the returned stage and source remain pinned for an eventual
/// independent publisher. Scratch is app-owned; failures retain owned stages.
pub fn convert(
    source: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    color: IffColor,
    alpha: AlphaAssociation,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<VerifiedRgba16> {
    convert_for_destination(
        source, scratch, scratch, tools, color, alpha, cancel, timeout,
    )
}

/// The stage is placed beside the eventual destination for no-clobber
/// same-volume publication. Scratch is a trusted app-owned directory.
pub fn convert_for_destination(
    source: &Path,
    destination_directory: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    color: IffColor,
    alpha: AlphaAssociation,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<VerifiedRgba16> {
    if alpha != AlphaAssociation::Straight {
        return Err(unsupported("Premultiplied alpha requires review"));
    }
    if ![
        source,
        destination_directory,
        scratch,
        tools.encoder,
        tools.decoder,
        tools.inspector,
    ]
    .iter()
    .all(|v| v.is_absolute())
        || scratch.to_str().is_none()
        || timeout.is_zero()
        || timeout > Duration::from_secs(600)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid IFF conversion request",
        ));
    }
    let _admission = crate::iff_preview_quota::acquire(scratch)?;
    let _destination_guard =
        crate::output_commit::journal_io::LockedDirectory::open(destination_directory)?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::other("Invalid deadline"))?;
    if std::fs::metadata(source)?.len() > LIMIT as u64 {
        return Err(unsupported("IFF exceeds supported size"));
    }
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if snapshot.identity.size > LIMIT as u64 {
        return Err(unsupported("IFF exceeds supported size"));
    }
    let source_pin = snapshot.pin_read_only(cancel)?;
    let mut data = Vec::new();
    File::open(source)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut data)?;
    let image = crate::iff_rgb_verify::decode_rgba16(&data)
        .map_err(|_| unsupported("IFF layout requires review"))?;
    let width = image.width;
    let height = image.height;
    let samples = image.rgba_be.clone();
    let png = crate::iff_safe_preview::rgba16_png(image, AlphaAssociation::Straight)?;
    source_pin.assert_unchanged(cancel)?;
    let input = StagedOutput::create(
        scratch,
        &scratch.join(format!("iff16-input-journal-{}", uuid::Uuid::new_v4())),
    )?;
    crate::batch_staging::track_unfinished_intermediate(&input)?;
    input.write_bounded(&png, LIMIT, cancel)?;
    let input_verified = input.capture_after_encoding(cancel)?;
    crate::batch_staging::track_intermediate(&input, &input_verified)?;
    use sha2::{Digest, Sha256};
    if input_verified.identity().sha256 != format!("{:x}", Sha256::digest(&png)) {
        return Err(io::Error::other("IFF input stage changed"));
    }
    let input_snapshot = SourceSnapshot::capture(input.path(), cancel)?;
    if &input_snapshot.identity != input_verified.identity() {
        return Err(io::Error::other("IFF input identity changed"));
    }
    let input_pin = input_snapshot.pin_read_only(cancel)?;
    let stage = crate::batch_staging::create_jxl(
        destination_directory,
        &scratch.join(format!("iff16-output-journal-{}", uuid::Uuid::new_v4())),
    )?;
    let args = [
        input.path().as_os_str().to_owned(),
        "-".into(),
        "--distance=0".into(),
        "--modular=1".into(),
        "--effort=4".into(),
        "--num_threads=1".into(),
        "--keep_invisible=1".into(),
        "--alpha_distance=0".into(),
        "--strip_alpha=0".into(),
        "--premultiply=0".into(),
        "-x".into(),
        format!("color_space={}", color.encoding()).into(),
    ];
    crate::stage_process::run_to_stage(
        tools.encoder,
        &args,
        &stage,
        STAGE_LIMIT,
        cancel,
        left(deadline)?,
    )
    .map_err(io::Error::other)?;
    let verified = stage.capture_after_encoding(cancel)?;
    let stage_snapshot = SourceSnapshot::capture(stage.path(), cancel)?;
    if &stage_snapshot.identity != verified.identity() {
        return Err(io::Error::other("IFF output stage changed"));
    }
    let stage_pin = stage_snapshot.pin_read_only(cancel)?;
    crate::iff_output::inspect_jxl(
        stage.path(),
        tools.inspector,
        color,
        cancel,
        left(deadline)?,
    )?;
    let report = crate::process_runner::run_tool(
        tools.inspector,
        &["-v".into(), stage.path().as_os_str().into()],
        cancel,
        left(deadline)?,
    )
    .map_err(io::Error::other)?;
    if report.stdout.len() >= 64_000 || report.stderr.len() >= 16_000 {
        return Err(io::Error::other("IFF output metadata report truncated"));
    }
    verify_straight_alpha(&format!("{}\n{}", report.stdout, report.stderr))?;
    let decoded = crate::process_runner::run_tool_binary(
        tools.decoder,
        &[
            stage.path().as_os_str().into(),
            "-".into(),
            "--output_format=png".into(),
            "--bits_per_sample=16".into(),
            format!("--color_space={}", color.encoding()).into(),
            "--num_threads=1".into(),
        ],
        cancel,
        left(deadline)?,
        LIMIT,
    )
    .map_err(io::Error::other)?;
    compare_png(&decoded, width, height, &samples)?;
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "IFF conversion cancelled",
        ));
    }
    input_pin.assert_unchanged(cancel)?;
    source_pin.assert_unchanged(cancel)?;
    stage_pin.assert_unchanged(cancel)?;
    let input_identity = input_snapshot.identity.clone();
    drop(input_pin);
    drop(input_snapshot);
    drop(input_verified);
    crate::iff_preview_cleanup::candidate(&input, &input_identity)?;
    drop(stage_snapshot);
    Ok(VerifiedRgba16 {
        stage,
        verified,
        source: snapshot,
        _source_pin: source_pin,
        _stage_pin: stage_pin,
        color,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn asymmetric_rgba16_roundtrips_all_samples_and_keeps_original() {
        let root = std::env::temp_dir().join(format!("jxl-iff16-convert-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let png = root.join("input.png");
        let source = root.join("source.iff");
        let samples: Vec<u8> = [
            0x1234u16, 0x3456, 0x789a, 0xcdef, 0x0123, 0x4567, 0x89ab, 0xfedc, 0x1357, 0x2468,
            0x369a, 0xeeee, 0x2345, 0x1555, 0x1777, 0,
        ]
        .into_iter()
        .flat_map(u16::to_be_bytes)
        .collect();
        {
            let mut writer = png::Encoder::new(File::create(&png).unwrap(), 2, 2);
            writer.set_color(png::ColorType::Rgba);
            writer.set_depth(png::BitDepth::Sixteen);
            writer
                .write_header()
                .unwrap()
                .write_image_data(&samples)
                .unwrap();
        }
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (oiio, encoder, decoder, inspector) = (
            bin.join("oiiotool.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        crate::process_runner::run_tool(
            &oiio,
            &[
                "--no-autopremult".into(),
                png.as_os_str().into(),
                "-d".into(),
                "uint16".into(),
                "--compression".into(),
                "none".into(),
                "-o".into(),
                source.as_os_str().into(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        assert_eq!(
            crate::iff_rgb_verify::decode_rgba16(&before)
                .unwrap()
                .rgba_be,
            samples
        );
        let tools = || Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        assert_eq!(
            convert(
                &source,
                &root,
                tools(),
                IffColor::Srgb,
                AlphaAssociation::Premultiplied,
                &AtomicBool::new(false),
                Duration::from_secs(30)
            )
            .err()
            .unwrap()
            .kind(),
            io::ErrorKind::Unsupported
        );
        assert!(convert(
            &source,
            &root,
            tools(),
            IffColor::Srgb,
            AlphaAssociation::Straight,
            &AtomicBool::new(true),
            Duration::from_secs(30)
        )
        .is_err());
        for (index, color) in [IffColor::Srgb, IffColor::LinearSrgb, IffColor::AcesCg]
            .into_iter()
            .enumerate()
        {
            let result = convert(
                &source,
                &root,
                tools(),
                color,
                AlphaAssociation::Straight,
                &AtomicBool::new(false),
                Duration::from_secs(30),
            )
            .unwrap();
            assert!(result.stage.path().exists());
            assert_eq!(fs::read(&source).unwrap(), before);
            let destination = root.join(format!("output-{index}.jxl"));
            let helper = bin.join("remove-original.exe");
            let receipt = crate::output_commit::commit_iff_rgba16_with_times(
                result,
                &source,
                &destination,
                &AtomicBool::new(false),
                Some(crate::output_times::TimestampPolicy {
                    helper: &helper,
                    creation: true,
                    modified: true,
                    timeout: Duration::from_secs(30),
                }),
            )
            .unwrap();
            assert_eq!(
                fs::metadata(&source).unwrap().modified().unwrap(),
                fs::metadata(&destination).unwrap().modified().unwrap()
            );
            assert_eq!(receipt.color, color);
            assert_eq!(receipt.destination, destination);
            assert!(receipt.completion_path.exists());
            let review = crate::output_commit::review_intent(&receipt.intent_path).unwrap();
            let evidence = match color {
                IffColor::Srgb => crate::output_commit::EncodingEvidence::IffRgba16StraightSrgb,
                IffColor::LinearSrgb => {
                    crate::output_commit::EncodingEvidence::IffRgba16StraightLinearSrgb
                }
                IffColor::AcesCg => crate::output_commit::EncodingEvidence::IffRgba16StraightAcesCg,
            };
            assert_eq!(review.intent.encoding_evidence, Some(evidence));
            assert_eq!(fs::read(&source).unwrap(), before);
        }
        let collision = root.join("collision.jxl");
        fs::write(&collision, b"existing output").unwrap();
        let staged = convert(
            &source,
            &root,
            tools(),
            IffColor::Srgb,
            AlphaAssociation::Straight,
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let stage_path = staged.stage.path().to_owned();
        assert!(crate::output_commit::commit_iff_rgba16(
            staged,
            &source,
            &collision,
            &AtomicBool::new(false)
        )
        .is_err());
        assert_eq!(fs::read(&collision).unwrap(), b"existing output");
        assert!(stage_path.exists());
        assert_eq!(fs::read(&source).unwrap(), before);
        let mut corrupted = before.clone();
        corrupted[43] = 1;
        fs::write(&source, corrupted).unwrap();
        assert_eq!(
            convert(
                &source,
                &root,
                tools(),
                IffColor::Srgb,
                AlphaAssociation::Straight,
                &AtomicBool::new(false),
                Duration::from_secs(30)
            )
            .err()
            .unwrap()
            .kind(),
            io::ErrorKind::Unsupported
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn decoded_sample_comparison_rejects_alpha_or_color_changes() {
        let sample = [0x12, 0x34, 0x23, 0x45, 0x34, 0x56, 0x45, 0x67];
        let image = crate::iff_rgb_verify::Rgba16Image {
            width: 1,
            height: 1,
            rgba_be: sample.to_vec(),
        };
        let png = crate::iff_safe_preview::rgba16_png(image, AlphaAssociation::Straight).unwrap();
        assert!(compare_png(&png, 1, 1, &sample).is_ok());
        let mut changed = sample;
        changed[7] ^= 1;
        assert!(compare_png(&png, 1, 1, &changed).is_err());
        assert!(compare_png(&png, 2, 1, &sample).is_err());
    }
    #[test]
    fn rejects_ambiguous_or_premultiplied_output_metadata() {
        let report = "JPEG XL image, 1x1, 16-bit RGB+Alpha\nNumber of color channels: 3\nNumber of extra channels: 1\nExtra channel 0:\n type: Alpha\n bits per sample: 16\n alpha premultiplied: 0 (Non-premultiplied)\nHave preview: 0\nHave animation: 0\nOrientation: 1 (Normal)\n";
        assert!(verify_straight_alpha(report).is_ok());
        for modified in [
            report.replace("alpha premultiplied: 0", "alpha premultiplied: 1"),
            report.replace("bits per sample: 16", "bits per sample: 8"),
            report.replace("Number of extra channels: 1", "Number of extra channels: 2"),
            format!("{report}\nNumber of extra channels: 1"),
        ] {
            assert!(verify_straight_alpha(&modified).is_err());
        }
    }
}
