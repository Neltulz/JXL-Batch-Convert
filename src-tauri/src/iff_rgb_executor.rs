//! Private narrow IFF RGB8 sRGB lossless conversion; no IPC or source actions.
//! Uses an independently decoded in-memory reference and read-pinned app-owned
//! intermediate. The shared Windows read-pin mapping and power-loss caveats apply.
use crate::{
    bmp_png_compare,
    bmp_verify::BmpRgb,
    iff_rgb_verify,
    output_commit::CommitReceipt,
    output_transaction::{StagedOutput, VerifiedStage},
    resource_estimate::{JobResources, ResourceBudget},
    resource_monitor::{live_probe, monitored, probe_resources, ResourceReserves},
    source_identity::SourceSnapshot,
};
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
const LIMIT: usize = 16 * 1024 * 1024;
pub(crate) struct IffConvertedStage {
    stage: StagedOutput,
    verified: VerifiedStage,
    source: PathBuf,
    snapshot: SourceSnapshot,
}
impl IffConvertedStage {
    pub(crate) fn into_parts(self) -> (StagedOutput, VerifiedStage, PathBuf, SourceSnapshot) {
        (self.stage, self.verified, self.source, self.snapshot)
    }
}
pub struct Tools<'a> {
    pub encoder: &'a Path,
    pub decoder: &'a Path,
    pub inspector: &'a Path,
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "IFF deadline expired"))
}
pub fn convert(
    source: &Path,
    destination: &Path,
    scratch: &Path,
    journal: &Path,
    tools: Tools<'_>,
    color: crate::iff_inspection::IffColor,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<CommitReceipt> {
    let paths = [
        destination.to_owned(),
        scratch.to_owned(),
        journal.to_owned(),
    ];
    monitored(
        cancel,
        || live_probe(&paths, reserves),
        |child_cancel| {
            crate::publication_phase::single(convert_inner(
                source,
                destination,
                scratch,
                journal,
                tools,
                color,
                budget,
                reserves,
                timeout,
                child_cancel,
                None,
                None,
            ))
        },
    )
}
pub(crate) async fn convert_inner(
    source: &Path,
    destination: &Path,
    scratch: &Path,
    journal: &Path,
    tools: Tools<'_>,
    color: crate::iff_inspection::IffColor,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    timeout: Duration,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
    source_guard: Option<(SourceSnapshot, crate::source_identity::ReadPin)>,
) -> io::Result<CommitReceipt> {
    if color != crate::iff_inspection::IffColor::Srgb
        || !source.is_absolute()
        || !destination.is_absolute()
        || !scratch.is_absolute()
        || !journal.is_absolute()
        || ![tools.encoder, tools.decoder, tools.inspector]
            .iter()
            .all(|p| p.is_absolute())
        || timeout.is_zero()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid IFF conversion request",
        ));
    }
    let directory = destination
        .parent()
        .ok_or_else(|| io::Error::other("Output directory missing"))?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::other("Invalid timeout"))?;
    let estimate = JobResources {
        memory_bytes: 768u64.max(reserves.job_memory_mib()) * 1024 * 1024,
        temporary_bytes: LIMIT as u64,
        output_bytes: LIMIT as u64,
    };
    let _reservation = budget.reserve(estimate, cancel, |needed, active| {
        probe_resources(directory, journal, needed, active, reserves)?;
        probe_resources(scratch, journal, needed, active, reserves)
    })?;
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    let _source_pin = source_snapshot.pin_read_only(cancel)?;
    if source_snapshot.identity.size > LIMIT as u64 {
        return Err(io::Error::other("IFF exceeds byte limit"));
    }
    let mut input = Vec::new();
    File::open(source)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut input)?;
    let image = iff_rgb_verify::decode(&input)
        .map_err(|_| io::Error::new(io::ErrorKind::Unsupported, "IFF layout needs review"))?;
    source_snapshot.assert_unchanged(cancel)?;
    let mut ppm = format!("P6\n{} {}\n255\n", image.width, image.height).into_bytes();
    ppm.extend_from_slice(&image.rgb);
    if ppm.len() > LIMIT {
        return Err(io::Error::other("IFF intermediate exceeds byte limit"));
    }
    let input_stage = StagedOutput::create(
        scratch,
        &scratch.join(format!("iff-input-{}", uuid::Uuid::new_v4())),
    )?;
    crate::batch_staging::track_unfinished_intermediate(&input_stage)?;
    input_stage.write_bounded(&ppm, LIMIT, cancel)?;
    let input_verified = input_stage.capture_after_encoding(cancel)?;
    crate::batch_staging::track_intermediate(&input_stage, &input_verified)?;
    use sha2::{Digest, Sha256};
    if input_verified.identity().sha256 != format!("{:x}", Sha256::digest(&ppm)) {
        return Err(io::Error::other("IFF intermediate changed"));
    }
    let input_snapshot = SourceSnapshot::capture(input_stage.path(), cancel)?;
    let _input_pin = input_snapshot.pin_read_only(cancel)?;
    let stage = crate::batch_staging::create_jxl(directory, journal)?;
    let encoded = crate::process_runner::run_tool_binary(
        tools.encoder,
        &[
            input_stage.path().as_os_str().into(),
            "-".into(),
            "--distance=0".into(),
            "--modular=1".into(),
            "--effort=4".into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining(deadline)?,
        LIMIT,
    )
    .map_err(io::Error::other)?;
    stage.write_bounded(&encoded, LIMIT, cancel)?;
    let verified = stage.capture_after_encoding(cancel)?;
    if verified.identity().sha256 != format!("{:x}", Sha256::digest(&encoded)) {
        return Err(io::Error::other("IFF output stage changed"));
    }
    {
        let output_snapshot = SourceSnapshot::capture(stage.path(), cancel)?;
        let _output_pin = output_snapshot.pin_read_only(cancel)?;
        crate::iff_output::inspect_jxl(
            stage.path(),
            tools.inspector,
            crate::iff_inspection::IffColor::Srgb,
            cancel,
            remaining(deadline)?,
        )?;
        let decoded = crate::process_runner::run_tool_binary(
            tools.decoder,
            &[
                stage.path().as_os_str().into(),
                "-".into(),
                "--output_format=png".into(),
                "--num_threads=1".into(),
            ],
            cancel,
            remaining(deadline)?,
            LIMIT,
        )
        .map_err(io::Error::other)?;
        let expected = BmpRgb {
            width: image.width,
            height: image.height,
            pixels: image.rgb,
        };
        bmp_png_compare::compare_bytes(&expected, &decoded, cancel)?;
        output_snapshot.assert_unchanged(cancel)?;
    }
    input_snapshot.assert_unchanged(cancel)?;
    verified.assert_unchanged(cancel)?;
    source_snapshot.assert_unchanged(cancel)?;
    probe_resources(
        directory,
        journal,
        estimate,
        JobResources {
            memory_bytes: 0,
            temporary_bytes: 0,
            output_bytes: 0,
        },
        reserves,
    )?;
    drop((input, ppm, encoded));
    drop(_reservation);
    drop((source_guard, _source_pin, _input_pin, input_verified, input_snapshot));
    let (stage, verified, source_snapshot) = crate::publication_phase::Detached::new(stage, verified, source_snapshot).resume(cancel).await?;
    crate::output_commit::commit_iff_rgb(
        IffConvertedStage {
            stage,
            verified,
            source: source.to_owned(),
            snapshot: source_snapshot,
        },
        source,
        destination,
        cancel,
        timestamps,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn real_narrow_iff_conversion_and_collision_preserve_original() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let oiio = bin.join("oiiotool.exe");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        if [&oiio, &encoder, &decoder, &inspector]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("iff-executor-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.iff");
        let ppm = root.join("source.ppm");
        let out = root.join("source.jxl");
        let journal = root.join("journal");
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        let mut image = b"P6\n2 2\n255\n".to_vec();
        image.extend([255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        fs::write(&ppm, image).unwrap();
        crate::process_runner::run_tool(
            &oiio,
            &[
                ppm.as_os_str().into(),
                "-d".into(),
                "uint8".into(),
                "--compression".into(),
                "none".into(),
                "-o".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        let run = || {
            convert(
                &source,
                &out,
                &root,
                &journal,
                Tools {
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector,
                },
                crate::iff_inspection::IffColor::Srgb,
                &ResourceBudget::default(),
                ResourceReserves::new(64, 128).unwrap(),
                timeout,
                &cancel,
            )
        };
        assert!(convert(
            &source,
            &out,
            &root,
            &journal,
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector
            },
            crate::iff_inspection::IffColor::LinearSrgb,
            &ResourceBudget::default(),
            ResourceReserves::new(64, 128).unwrap(),
            timeout,
            &cancel
        )
        .is_err());
        let compressed = root.join("compressed.iff");
        crate::process_runner::run_tool(
            &oiio,
            &[
                "--create".into(),
                "2x2".into(),
                "3".into(),
                "--fill:color=0.25,0.5,0.75".into(),
                "2x2".into(),
                "-d".into(),
                "uint8".into(),
                "-o".into(),
                compressed.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        let compressed_bytes = fs::read(&compressed).unwrap();
        assert!(convert(
            &compressed,
            &compressed.with_extension("jxl"),
            &root,
            &journal,
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector
            },
            crate::iff_inspection::IffColor::Srgb,
            &ResourceBudget::default(),
            ResourceReserves::new(64, 128).unwrap(),
            timeout,
            &cancel
        )
        .is_err());
        assert_eq!(fs::read(&compressed).unwrap(), compressed_bytes);
        assert!(!compressed.with_extension("jxl").exists());
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(run().is_err());
        assert!(!out.exists());
        cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        fs::write(&out, b"existing").unwrap();
        assert!(run().is_err());
        assert_eq!(fs::read(&out).unwrap(), b"existing");
        assert_eq!(fs::read(&source).unwrap(), original);
        fs::remove_file(&out).unwrap();
        let receipt = run().unwrap();
        assert!(receipt.intent_path.is_file());
        assert!(receipt.completion_path.is_file());
        assert_eq!(fs::read(&source).unwrap(), original);
        assert!(out.is_file());
        fs::remove_dir_all(root).unwrap();
    }
}
