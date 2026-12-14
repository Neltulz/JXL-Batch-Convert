//! Private TIFF-to-JXL conversion, with independently decoded pinned samples.
//! No IPC or original-action capability is provided.
use crate::{
    output_transaction::{StagedOutput, VerifiedStage},
    pixel_conversion::{PngEncoding, Tools},
    source_identity::{SourceIdentity, SourceSnapshot},
    tiff_reference::Reference,
    verification::{verify_original_eligibility, SourceInfo},
};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
const LIMIT: usize = 16 * 1024 * 1024;
pub(crate) struct TiffStage {
    stage: StagedOutput,
    verified: VerifiedStage,
    source_path: PathBuf,
    snapshot: SourceSnapshot,
    reference: Reference,
    lossy: bool,
}
impl TiffStage {
    pub(crate) fn into_parts(
        self,
    ) -> (
        (StagedOutput, VerifiedStage, PathBuf, SourceSnapshot),
        Reference,
        bool,
    ) {
        (
            (self.stage, self.verified, self.source_path, self.snapshot),
            self.reference,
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
        if data.len() > (20 * 1024 * 1024usize).saturating_sub(self.0.len()) {
            return Err(invalid("TIFF intermediate exceeds limit"));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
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
        let mut enc = png::Encoder::new(&mut png, reference.width, reference.height);
        enc.set_color(if reference.alpha {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        });
        enc.set_depth(if reference.depth == 16 {
            png::BitDepth::Sixteen
        } else {
            png::BitDepth::Eight
        });
        enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        enc.write_header()
            .map_err(io::Error::other)?
            .write_image_data(reference.pixels())
            .map_err(io::Error::other)?;
    }
    let intermediate = StagedOutput::create(scratch, journal)?;
    let mut writer = intermediate.begin_stream(20 * 1024 * 1024, cancel)?;
    writer.write_chunk(&png.0, cancel)?;
    writer.finish(cancel)?;
    let verified_input = intermediate.capture_after_encoding(cancel)?;
    let input_identity = verified_input.identity().clone();
    let input_snapshot = SourceSnapshot::capture(intermediate.path(), cancel)?;
    if input_snapshot.identity != input_identity {
        return Err(invalid("TIFF intermediate changed"));
    }
    let input_pin = input_snapshot.pin_read_only(cancel)?;
    let output_dir = destination
        .parent()
        .ok_or_else(|| invalid("Missing output directory"))?;
    let stage = StagedOutput::create(output_dir, journal)?;
    let args = crate::encoder_arguments::encoder_arguments(
        intermediate.path(),
        Path::new("-"),
        encoding.encoder(),
        encoding.threads(),
        false,
    )
    .into_iter()
    .map(Into::into)
    .collect::<Vec<_>>();
    crate::stage_process::run_to_stage(
        tools.encoder,
        &args,
        &stage,
        32 * 1024 * 1024,
        cancel,
        remaining(deadline)?,
    )
    .map_err(io::Error::other)?;
    let verified = stage.capture_after_encoding(cancel)?;
    let decoded = crate::process_runner::run_tool_binary(
        tools.decoder,
        &[
            stage.path().as_os_str().into(),
            "-".into(),
            "--output_format=png".into(),
            format!("--bits_per_sample={}", reference.depth).into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining(deadline)?,
        LIMIT,
    )
    .map_err(io::Error::other)?;
    reference.verify_png(&decoded, encoding.encoder().distance == 0.0, cancel)?;
    let report = crate::process_runner::run_tool(
        tools.inspector,
        &["-v".into(), stage.path().as_os_str().into()],
        cancel,
        remaining(deadline)?,
    )
    .map_err(io::Error::other)?;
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
    if !verify_original_eligibility(
        Some(&info),
        Some(reference.depth),
        true,
        Some(&format!("{}\n{}", report.stdout, report.stderr)),
    )
    .verified
    {
        return Err(invalid("TIFF output metadata verification failed"));
    }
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
        reference,
        lossy: encoding.encoder().distance > 0.0,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tiff::{
        encoder::{colortype, TiffEncoder},
        tags::ExtraSamples,
    };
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
        for depth in [8, 16] {
            for alpha in [false, true] {
                let source = root.join(format!("{depth}-{alpha}.tif"));
                {
                    let mut file = fs::File::create(&source).unwrap();
                    let mut t = TiffEncoder::new(&mut file).unwrap();
                    if depth == 8 {
                        let mut image = t.new_image::<colortype::RGB8>(2, 1).unwrap();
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
                    let destination = root.join(format!("{depth}-{alpha}-{distance}.jxl"));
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
                        true,
                        Duration::from_secs(30),
                        &cancel,
                    )
                    .unwrap();
                    assert!(stage.stage.path().is_file());
                    drop(stage);
                    assert_eq!(fs::read(&source).unwrap(), before);
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }
}
