//! Private single-file, bounded RGB EXR encoding experiment. No IPC or source actions.
//! Output publication is journaled and no-clobber; power-loss durability and writable
//! mappings remain limitations of the underlying verification and commit primitives.
use crate::{
    exr_inspection::LinearColor,
    exr_rgb_pipeline,
    output_transaction::{StagedOutput, VerifiedStage},
    resource_estimate::{JobResources, ResourceBudget},
    resource_monitor::{live_probe, monitored, probe_resources, ResourceReserves},
    source_identity::SourceSnapshot,
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

pub(crate) struct RgbConvertedStage {
    stage: StagedOutput,
    verified: VerifiedStage,
    source: PathBuf,
    snapshot: SourceSnapshot,

}
impl crate::near_comparison::Candidate for RgbConvertedStage {
    fn bytes(&self) -> u64 { self.verified.identity().size }
    fn discard_candidate(self) -> io::Result<()> {
        let Self { stage, verified, .. } = self;
        crate::near_comparison::discard(stage, verified)
    }
}
impl RgbConvertedStage {
    pub(crate) fn into_parts(
        self,
    ) -> (StagedOutput, VerifiedStage, PathBuf, SourceSnapshot) {
        (self.stage, self.verified, self.source, self.snapshot)
    }
    async fn for_publication(self, cancel: &AtomicBool) -> io::Result<Self> {
        let Self { stage, verified, source, snapshot } = self;
        let (stage, verified, snapshot) = crate::publication_phase::Detached::new(stage, verified, snapshot).resume(cancel).await?;
        Ok(Self {stage, verified, source, snapshot})
    }
}
#[derive(Clone, Copy)]
pub struct Tools<'a> {
    pub helper: &'a Path,
    pub magick: &'a Path,
    pub encoder: &'a Path,
    pub decoder: &'a Path,
    pub inspector: &'a Path,
}
fn bad(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, s)
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "EXR conversion deadline expired"))
}
/// All paths and tools must be selected by trusted backend code. No source is changed.
pub fn convert(
    source: &Path,
    destination: &Path,
    scratch: &Path,
    journal: &Path,
    tools: Tools<'_>,
    color: LinearColor,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<crate::output_commit::CommitReceipt> {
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
    color: LinearColor,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    timeout: Duration,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
    source_guard: Option<(SourceSnapshot, crate::source_identity::ReadPin)>,
) -> io::Result<crate::output_commit::CommitReceipt> {
    let stage = prepare_encoded(
        source,
        destination,
        scratch,
        journal,
        tools,
        color,
        budget,
        reserves,
        timeout,
        cancel,
        None,
        false,
    )?;
    drop(source_guard);
    let stage = stage.for_publication(cancel).await?;
    crate::output_commit::commit_exr_rgb(stage, source, destination, cancel, timestamps)
}
#[derive(Clone, Copy, Debug)]
pub struct LossyExrEncoding {
    distance: f64,
    effort: u8,
}
impl LossyExrEncoding {
    pub fn validate(value: &crate::pixel_conversion::PngEncoding) -> io::Result<Self> {
        let v = value.encoder();
        if !(0.1..=5.0).contains(&v.distance)
            || !(1..=9).contains(&v.effort)
            || !v.force_vardct
            || v.math_mode != "vardct"
            || value.threads() != 1
            || !matches!(
                v.output_bit_depth,
                crate::encoder_arguments::OutputBitDepth::Auto
            )
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Unsupported lossy EXR settings",
            ));
        }
        Ok(Self {
            distance: v.distance,
            effort: v.effort,
        })
    }
    pub fn distance(self) -> f64 {
        self.distance
    }
    pub fn effort(self) -> u8 {
        self.effort
    }
}
pub(crate) async fn convert_inner_lossy(
    source: &Path,
    destination: &Path,
    scratch: &Path,
    journal: &Path,
    tools: Tools<'_>,
    color: LinearColor,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    timeout: Duration,
    cancel: &AtomicBool,
    encoding: LossyExrEncoding,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
    source_guard: Option<(SourceSnapshot, crate::source_identity::ReadPin)>,
    comparison: Option<&mut crate::near_comparison::Comparison<'_>>,
) -> io::Result<crate::near_comparison::Winner<crate::output_commit::LossyExrReceipt, crate::output_commit::CommitReceipt>> {
    use crate::near_comparison::Winner;
    let comparing = comparison.is_some();
    let encode = |settings| prepare_encoded(source, destination, scratch, journal, tools, color, budget, reserves,
        timeout, cancel, settings, comparing);
    let selected = if let Some(comparison) = comparison {
        let winner = comparison.encode(|| encode(Some(encoding)), || encode(None), destination, cancel)?;
        (winner, comparison.plan.target)
    } else { (Winner::Near(encode(Some(encoding))?), destination) };
    drop(source_guard);
    match selected {
        (Winner::Near(stage), _) => crate::output_commit::commit_lossy_exr(
            stage.for_publication(cancel).await?, source, destination, cancel, timestamps).map(Winner::Near),
        (Winner::Lossless(stage), target) => crate::output_commit::commit_exr_rgb(
            stage.for_publication(cancel).await?, source, target, cancel, timestamps).map(Winner::Lossless),
    }
}
fn prepare_encoded(
    source: &Path,
    destination: &Path,
    scratch: &Path,
    journal: &Path,
    tools: Tools<'_>,
    color: LinearColor,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    timeout: Duration,
    cancel: &AtomicBool,
    encoding: Option<LossyExrEncoding>,
    comparing: bool,
) -> io::Result<RgbConvertedStage> {
    if !source.is_absolute()
        || !destination.is_absolute()
        || !scratch.is_absolute()
        || !journal.is_absolute()
        || !tools.encoder.is_absolute()
        || timeout.is_zero()
    {
        return Err(bad("Invalid EXR conversion request"));
    }
    let destination_dir = destination
        .parent()
        .ok_or_else(|| bad("Missing output directory"))?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| bad("Invalid deadline"))?;
    let estimate = JobResources {
        memory_bytes: (768_u64.max(reserves.job_memory_mib())) * 1024 * 1024,
        temporary_bytes: 16 * 1024 * 1024,
        output_bytes: crate::near_comparison::output_budget(16 * 1024 * 1024, comparing),
    };
    let _reservation = budget.reserve(estimate, cancel, |job, active| {
        probe_resources(destination_dir, journal, job, active, reserves)?;
        probe_resources(scratch, journal, job, active, reserves)
    })?;
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    let preview_tools = exr_rgb_pipeline::Tools {
        helper: tools.helper,
        magick: tools.magick,
        decoder: tools.decoder,
        inspector: tools.inspector,
    };
    let prepared = exr_rgb_pipeline::prepare(
        source,
        scratch,
        &preview_tools,
        color,
        16 * 1024 * 1024,
        remaining(deadline)?,
        cancel,
    )?;
    if prepared.header.color != color {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "EXR embedded color differs from requested interpretation",
        ));
    }
    snapshot.assert_unchanged(cancel)?;
    let stage = crate::batch_staging::create_jxl(destination_dir, journal)?;
    let encoded = crate::process_runner::run_tool_binary(
        tools.encoder,
        &[
            prepared.path.as_os_str().into(),
            "-".into(),
            format!("--distance={}", encoding.map_or(0.0, |e| e.distance)).into(),
            format!("--modular={}", if encoding.is_some() { 0 } else { 1 }).into(),
            format!("--effort={}", encoding.map_or(4, |e| e.effort)).into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining(deadline)?,
        16 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    stage.write_bounded(&encoded, 16 * 1024 * 1024, cancel)?;
    let verified = stage.capture_after_encoding(cancel)?;
    use sha2::{Digest, Sha256};
    if verified.identity().sha256 != format!("{:x}", Sha256::digest(&encoded)) {
        return Err(io::Error::other("Encoded stage changed"));
    }
    if encoding.is_some() {
        prepared.verify_lossy(stage.path(), &preview_tools, remaining(deadline)?, cancel)?;
    } else {
        prepared.verify_lossless(
            stage.path(),
            &preview_tools,
            true,
            remaining(deadline)?,
            cancel,
        )?;
    }
    snapshot.assert_unchanged(cancel)?;
    verified.assert_unchanged(cancel)?;
    probe_resources(
        destination_dir,
        journal,
        estimate,
        JobResources {
            memory_bytes: 0,
            temporary_bytes: 0,
            output_bytes: 0,
        },
        reserves,
    )?;
    let capability = RgbConvertedStage {
        stage,
        verified,
        source: source.to_owned(),
        snapshot,
    };
    Ok(capability)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process_runner::run_tool;
    use std::fs;
    #[test]
    fn failed_live_probe_cancels_work_and_preserves_source() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let root = std::env::temp_dir().join(format!("jxl-monitor-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
        fs::write(&source, b"original").unwrap();
        let calls = AtomicUsize::new(0);
        let result = monitored(
            &AtomicBool::new(false),
            || {
                if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    Ok(())
                } else {
                    Err(io::Error::other("reserve exhausted"))
                }
            },
            |child| {
                let deadline = Instant::now() + Duration::from_secs(5);
                while !child.load(Ordering::Acquire) && Instant::now() < deadline {
                    std::thread::yield_now();
                }
                assert!(child.load(Ordering::Acquire));
                Err::<(), _>(io::Error::new(io::ErrorKind::Interrupted, "cancelled"))
            },
        );
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("reserve exhausted"));
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_lossless_conversion_preserves_source_and_never_clobbers() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let helper = base.join("exr-alpha.exe");
        let magick = base.join("imagemagick/magick.exe");
        let encoder = base.join("cjxl.exe");
        let decoder = base.join("djxl.exe");
        let inspector = base.join("jxlinfo.exe");
        let oiio = base.join("oiiotool.exe");
        if [&helper, &magick, &encoder, &decoder, &inspector, &oiio]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-rgb-job-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
        let dest = root.join("output.jxl");
        let journal = root.join("journal");
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        run_tool(
            &oiio,
            &[
                "--create".into(),
                "2x2".into(),
                "3".into(),
                "--fill:color=0.125,0.5,0.75".into(),
                "2x2".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        let run = || {
            convert(
                &source,
                &dest,
                &root,
                &journal,
                Tools {
                    helper: &helper,
                    magick: &magick,
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector,
                },
                LinearColor::Srgb,
                &ResourceBudget::default(),
                ResourceReserves::new(64, 128).unwrap(),
                timeout,
                &cancel,
            )
        };
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(run().is_err());
        assert!(!dest.exists());
        assert_eq!(fs::read(&source).unwrap(), before);
        cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        fs::write(&dest, b"existing").unwrap();
        assert!(run().is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"existing");
        assert_eq!(fs::read(&source).unwrap(), before);
        fs::remove_file(&dest).unwrap();
        let receipt = run().unwrap();
        assert!(receipt.intent_path.is_file());
        assert!(receipt.completion_path.is_file());
        assert!(dest.is_file());
        assert_eq!(fs::read(&source).unwrap(), before);
        let review = crate::output_commit::review_intent(&receipt.intent_path).unwrap();
        assert!(review.completion_marker_present);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_lossy_hdr_conversion_preserves_source_and_never_clobbers() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let helper = base.join("exr-alpha.exe");
        let magick = base.join("imagemagick/magick.exe");
        let encoder = base.join("cjxl.exe");
        let decoder = base.join("djxl.exe");
        let inspector = base.join("jxlinfo.exe");
        let oiio = base.join("oiiotool.exe");
        if [&helper, &magick, &encoder, &decoder, &inspector, &oiio]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-rgb-job-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
        let dest = root.join("output.jxl");
        let journal = root.join("journal");
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        run_tool(
            &oiio,
            &[
                "--create".into(),
                "2x2".into(),
                "3".into(),
                "--fill:color=0.125,1.5,4".into(),
                "2x2".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        let run = || {
            crate::publication_phase::single(convert_inner_lossy(
                &source,
                &dest,
                &root,
                &journal,
                Tools {
                    helper: &helper,
                    magick: &magick,
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector,
                },
                LinearColor::Srgb,
                &ResourceBudget::default(),
                ResourceReserves::new(64, 128).unwrap(),
                timeout,
                &cancel,
                LossyExrEncoding {
                    distance: 1.0,
                    effort: 4,
                },
                Some(crate::output_times::TimestampPolicy {
                    helper: &base.join("remove-original.exe"),
                    creation: true,
                    modified: true,
                    timeout,
                }),
                None,
                None,
            ))
        };
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(run().is_err());
        assert!(!dest.exists());
        assert_eq!(fs::read(&source).unwrap(), before);
        cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        fs::write(&dest, b"existing").unwrap();
        assert!(run().is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"existing");
        assert_eq!(fs::read(&source).unwrap(), before);
        fs::remove_file(&dest).unwrap();
        let crate::near_comparison::Winner::Near(receipt) = run().unwrap() else { panic!("unexpected comparison") };
        assert!(receipt.intent_path.is_file());
        assert!(receipt.completion_path.is_file());
        assert!(dest.is_file());
        assert_eq!(fs::read(&source).unwrap(), before);
        let review = crate::output_commit::review_intent(&receipt.intent_path).unwrap();
        assert!(review.completion_marker_present);
        fs::remove_dir_all(root).unwrap();
    }
}
