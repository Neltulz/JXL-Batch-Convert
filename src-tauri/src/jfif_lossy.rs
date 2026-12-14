//! Private lossy JFIF experiment: metadata and decode checks, not pixel equality.
//! The returned stage is not a publication or original-action capability.
use crate::{
    output_transaction::{StagedOutput, VerifiedStage},
    pixel_conversion::Tools,
    resource_estimate::{JobResources, ResourceBudget},
    resource_monitor::{live_probe, monitored, probe_resources, ResourceReserves},
    source_identity::{SourceIdentity, SourceSnapshot},
    verification::{verify_original_eligibility, SourceInfo},
};
use std::{
    io,
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
const LIMIT: usize = 16 * 1024 * 1024;
pub struct LossyJfifStage {
    stage: StagedOutput,
    verified: VerifiedStage,
    source: SourceSnapshot,
    _source_pin: crate::source_identity::ReadPin,
    _stage_pin: crate::source_identity::ReadPin,
}
pub(crate) struct FallbackPlan<'a> {
    pub base: &'a Path,
    pub checkpoint: &'a crate::checkpoint::QueueCheckpoint,
    pub id: &'a str,
    pub rename_new: bool,
}

pub(crate) fn execute(
    job: crate::raster_batch::RasterJob,
    control: &crate::batch_scheduler::BatchControl,
    cancel: &AtomicBool,
    tools: &Tools<'_>,
    timeout: Duration,
    distance: f64,
    effort: u8,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    failure: &std::sync::Mutex<Option<String>>,
    retry: Option<crate::output_commit::RenameRetry<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
    fallback: Option<FallbackPlan<'_>>,
) -> crate::checkpointed_batch::Outcome<crate::mixed_batch::MixedReceipt, io::Error> {
    use crate::checkpointed_batch::Outcome;
    use serde_json::json;
    use std::sync::atomic::Ordering;
    let name = job
        .source
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("source")
        .to_owned();
    match job.destination.try_exists() {
        Ok(true) if retry.is_none() => {
            return Outcome::Skipped {
                value: crate::mixed_batch::MixedReceipt::LossyJfif(None),
                record: json!({"name":name,"status":"skipped","outputPath":job.destination,"message":"Output already exists"}),
            }
        }
        Err(error) => {
            return Outcome::Failure {
                record: json!({"name":name,"status":"error","message":error.to_string()}),
                error,
            }
        }
        Ok(_) => (),
    }
    let checkpoint_failed = AtomicBool::new(false);
    let started = Instant::now();
    let result = (|| {
        if control.is_cancelled() || cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        let snapshot = SourceSnapshot::capture(&job.source, cancel)?;
        if snapshot.identity != job.expected_identity {
            return Err(io::Error::other("Source changed since batch acceptance"));
        }
        let _pin = snapshot.pin_read_only(cancel)?;
        let crate::raster_batch::RasterKind::Jfif { reference_decoder } = &job.kind else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "JFIF decoder missing",
            ));
        };
        let directory = job
            .destination
            .parent()
            .ok_or_else(|| io::Error::other("Output directory missing"))?;
        let stage = convert_inner(
            &job.source,
            directory,
            &job.journal_dir,
            Tools {
                encoder: tools.encoder,
                decoder: tools.decoder,
                inspector: tools.inspector,
            },
            reference_decoder,
            true,
            distance,
            effort,
            budget,
            reserves,
            timeout,
            cancel,
            &job.expected_identity,
        )?;
        if let Some(plan) =
            fallback.filter(|_| stage.verified.identity().size >= stage.source.identity.size)
        {
            let destination = crate::mixed_output_plan::choose(
                plan.base,
                plan.rename_new,
                &mut std::collections::HashSet::new(),
            )?;
            if !plan.rename_new && destination.try_exists()? {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Lossless JPEG fallback output already exists",
                ));
            }
            let elapsed = started.elapsed();
            let remaining = timeout
                .checked_sub(elapsed)
                .filter(|v| !v.is_zero())
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::TimedOut, "JPEG fallback timed out")
                })?;
            let estimate = crate::resource_estimate::estimate(
                job.expected_identity.size,
                reserves.job_memory_mib(),
                None,
            )
            .map_err(io::Error::other)?;
            let _reservation = budget.reserve(estimate, cancel, |needed, active| {
                probe_resources(directory, &job.journal_dir, needed, active, reserves)
            })?;
            let converted = crate::pixel_conversion::convert_jpeg_lossless_with_limit(
                &job.source,
                directory,
                &job.journal_dir,
                tools.encoder,
                tools.decoder,
                cancel,
                remaining,
                &job.expected_identity,
                Some(estimate.output_bytes.max(1024 * 1024)),
            )?;
            // Active checkpoint transition precedes the first publication attempt.
            if let Err(error) =
                plan.checkpoint
                    .revise_active_jpeg_fallback(plan.id, &job.destination, &destination)
            {
                checkpoint_failed.store(true, Ordering::Release);
                return Err(error);
            }
            let mut update = |old: &Path, new: &Path| match plan
                .checkpoint
                .revise_active_output(plan.id, old, new)
            {
                Ok(()) => Ok(()),
                Err(e) => {
                    checkpoint_failed.store(true, Ordering::Release);
                    Err(e)
                }
            };
            let retry = if plan.rename_new {
                Some(crate::output_commit::RenameRetry {
                    base: plan.base,
                    checkpoint_update: &mut update,
                })
            } else {
                None
            };
            let mut receipt = crate::output_commit::commit_jpeg_fallback(
                converted,
                &job.source,
                &destination,
                cancel,
                retry,
                timestamps,
            )?;
            let retained_path = stage.path().to_owned();
            if stage.cleanup_owned().is_err() {
                receipt.retained_stage = Some(retained_path);
            }
            Ok(crate::mixed_batch::MixedReceipt::JpegFallback(Some(
                receipt,
            )))
        } else {
            let receipt = crate::output_commit::commit_lossy_jfif_with_policy(
                stage,
                &job.source,
                &job.destination,
                cancel,
                retry,
                timestamps,
            )?;
            Ok(crate::mixed_batch::MixedReceipt::LossyJfif(Some(receipt)))
        }
    })();
    if result
        .as_ref()
        .err()
        .is_some_and(crate::output_commit::is_publication_uncertain)
    {
        return crate::output_commit::uncertain_outcome(&name, result.err().unwrap());
    }
    if let Some(reason) = failure
        .lock()
        .ok()
        .filter(|_| result.is_err())
        .and_then(|v| v.clone())
    {
        return Outcome::Fatal(io::Error::other(format!(
            "Resource monitoring stopped the batch: {reason}"
        )));
    }
    if checkpoint_failed.load(Ordering::Acquire) {
        return Outcome::Fatal(io::Error::other(
            "Could not durably record JPEG fallback output",
        ));
    }
    match result {
        Ok(crate::mixed_batch::MixedReceipt::JpegFallback(Some(receipt))) => {
            let destination = receipt.destination.clone();
            let retained_stage = receipt.retained_stage.clone();
            Outcome::Success {
                value: crate::mixed_batch::MixedReceipt::JpegFallback(Some(receipt)),
                record: json!({"name":name,"status":"success","outputPath":destination,"encoding":"jpeg-transcode","effort":7,"requestedDistance":distance,"requestedEffort":effort,"fallback":true,"message":"Converted using lossless JPEG transcode fallback.","retainedTemporary":retained_stage,"originalAction":"kept"}),
            }
        }
        Ok(crate::mixed_batch::MixedReceipt::LossyJfif(Some(receipt))) => {
            let destination = receipt.destination.clone();
            Outcome::Success {
                value: crate::mixed_batch::MixedReceipt::LossyJfif(Some(receipt)),
                record: json!({"name":name,"status":"success","outputPath":destination,"encoding":"lossy-jfif","distance":distance,"effort":effort,"sourceColor":"sRGB-assumed","originalAction":"kept"}),
            }
        }
        Ok(_) => Outcome::Fatal(io::Error::other("Unexpected JPEG conversion receipt")),
        Err(error)
            if error.kind() == io::ErrorKind::Interrupted
                || control.is_cancelled()
                || cancel.load(Ordering::Relaxed) =>
        {
            Outcome::Cancelled
        }
        Err(error) if error.kind() == io::ErrorKind::Unsupported => Outcome::Failure {
            record: json!({"name":name,"status":"error","message":error.to_string()}),
            error,
        },
        Err(error) => Outcome::Failure {
            record: json!({"name":name,"status":"error","message":error.to_string()}),
            error,
        },
    }
}
impl LossyJfifStage {
    fn cleanup_owned(self) -> io::Result<()> {
        let Self {
            stage,
            verified,
            source: _,
            _source_pin,
            _stage_pin,
        } = self;
        let identity = verified.identity().clone();
        drop(_stage_pin);
        drop(verified);
        crate::iff_preview_cleanup::candidate(&stage, &identity)
    }
    pub fn path(&self) -> &Path {
        self.stage.path()
    }
    pub fn assert_unchanged(&self, cancel: &AtomicBool) -> io::Result<()> {
        self.source.assert_unchanged(cancel)?;
        self.verified.assert_unchanged(cancel)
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
        crate::source_identity::ReadPin,
    ) {
        let Self {
            stage,
            verified,
            source,
            _source_pin,
            _stage_pin,
        } = self;
        let path = source.path().to_owned();
        drop(_stage_pin);
        ((stage, verified, path, source), _source_pin)
    }
}
fn bad(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "JFIF deadline expired"))
}
fn check_ppm(data: &[u8], width: u32, height: u32) -> io::Result<()> {
    let header = format!("P6\n{width} {height}\n255\n");
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(3))
        .filter(|n| *n <= LIMIT)
        .ok_or_else(|| bad("Decoded image exceeds limit"))?;
    if !data.starts_with(header.as_bytes())
        || data.len()
            != header
                .len()
                .checked_add(pixels)
                .ok_or_else(|| bad("Decoded image exceeds limit"))?
    {
        return Err(bad("Decoded image dimensions or sample data are invalid"));
    }
    Ok(())
}

pub fn convert(
    source: &Path,
    destination_dir: &Path,
    journal: &Path,
    tools: Tools<'_>,
    reference_decoder: &Path,
    explicit_srgb: bool,
    distance: f64,
    effort: u8,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    timeout: Duration,
    cancel: &AtomicBool,
    expected: &SourceIdentity,
) -> io::Result<LossyJfifStage> {
    let paths = [destination_dir.to_owned(), journal.to_owned()];
    monitored(
        cancel,
        || live_probe(&paths, reserves),
        |child| {
            convert_inner(
                source,
                destination_dir,
                journal,
                tools,
                reference_decoder,
                explicit_srgb,
                distance,
                effort,
                budget,
                reserves,
                timeout,
                child,
                expected,
            )
        },
    )
}
pub(crate) fn convert_inner(
    source: &Path,
    destination_dir: &Path,
    journal: &Path,
    tools: Tools<'_>,
    reference_decoder: &Path,
    explicit_srgb: bool,
    distance: f64,
    effort: u8,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    timeout: Duration,
    cancel: &AtomicBool,
    expected: &SourceIdentity,
) -> io::Result<LossyJfifStage> {
    if !explicit_srgb
        || !source.is_absolute()
        || !destination_dir.is_absolute()
        || !journal.is_absolute()
        || ![
            tools.encoder,
            tools.decoder,
            tools.inspector,
            reference_decoder,
        ]
        .iter()
        .all(|p| p.is_absolute())
        || !distance.is_finite()
        || !(0.1..=5.0).contains(&distance)
        || !(1..=9).contains(&effort)
        || timeout.is_zero()
    {
        return Err(bad("Unsupported lossy JFIF request"));
    }
    let name = source
        .to_str()
        .filter(|s| !s.contains(['[', ']', '%', '\r', '\n']))
        .ok_or_else(|| bad("Ambiguous JPEG path"))?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| bad("Invalid deadline"))?;
    let estimate = JobResources {
        memory_bytes: 768u64.max(reserves.job_memory_mib()) * 1024 * 1024,
        temporary_bytes: 0,
        output_bytes: LIMIT as u64,
    };
    let _reservation = budget.reserve(estimate, cancel, |needed, active| {
        probe_resources(destination_dir, journal, needed, active, reserves)
    })?;
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if &snapshot.identity != expected {
        return Err(bad("JPEG source changed since acceptance"));
    }
    let source_pin = snapshot.pin_read_only(cancel)?;
    let approved_srgb = reference_decoder
        .parent()
        .ok_or_else(|| bad("Missing decoder directory"))?
        .join("sRGB.icc");
    let photo = crate::jpeg_icc::inspect_photo(source, &approved_srgb).map_err(|_| {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "JFIF layout or metadata needs review",
        )
    })?;
    let info = &photo.frame;
    let samples = (info.width as usize)
        .checked_mul(info.height as usize)
        .and_then(|n| n.checked_mul(3))
        .filter(|n| *n > 0 && *n <= 12 * 1024 * 1024)
        .ok_or_else(|| bad("JPEG dimensions exceed limit"))?;
    let rgb = crate::process_runner::run_tool_binary(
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
            format!("JPEG:{name}").into(),
            "-auto-orient".into(),
            "-colorspace".into(),
            "sRGB".into(),
            "-depth".into(),
            "8".into(),
            "RGB:-".into(),
        ],
        cancel,
        remaining(deadline)?,
        samples,
    )
    .map_err(io::Error::other)?;
    if rgb.len() != samples {
        return Err(bad("Source decoder returned unexpected sample count"));
    }
    snapshot.assert_unchanged(cancel)?;
    let stage = StagedOutput::create(destination_dir, journal)?;
    let encoded = crate::process_runner::run_tool_binary(
        tools.encoder,
        &[
            source.as_os_str().into(),
            "-".into(),
            "--lossless_jpeg=0".into(),
            format!("--distance={distance}").into(),
            "--modular=0".into(),
            format!("--effort={effort}").into(),
            "--num_threads=1".into(),
            "--container=1".into(),
        ],
        cancel,
        remaining(deadline)?,
        LIMIT,
    )
    .map_err(io::Error::other)?;
    stage.write_bounded(&encoded, LIMIT, cancel)?;
    let verified = stage.capture_after_encoding(cancel)?;
    use sha2::{Digest, Sha256};
    if verified.identity().sha256 != format!("{:x}", Sha256::digest(&encoded)) {
        return Err(bad("Encoded stage changed"));
    }
    let output = SourceSnapshot::capture(stage.path(), cancel)?;
    let stage_pin = output.pin_read_only(cancel)?;
    let report = crate::process_runner::run_tool(
        tools.inspector,
        &["-v".into(), stage.path().as_os_str().into()],
        cancel,
        remaining(deadline)?,
    )
    .map_err(io::Error::other)?;
    if report.stdout.len() >= 64000 || report.stderr.len() >= 16000 {
        return Err(bad("Inspector output truncated"));
    }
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
    if let Some(icc) = photo.icc.as_ref() {
        crate::jpeg_icc::verify_jxl_profile(
            stage.path(),
            reference_decoder,
            icc,
            cancel,
            remaining(deadline)?,
        )?;
    }
    let verify = if photo.icc.is_some() {
        crate::verification::verify_with_matched_srgb_profile
    } else {
        verify_original_eligibility
    };
    let metadata = verify(
        Some(&declared),
        Some(8),
        true,
        Some(&format!("{}\n{}", report.stdout, report.stderr)),
    );
    if !metadata.verified
        || !crate::verification::verify_exact_orientation(
            &format!("{}\n{}", report.stdout, report.stderr),
            info.orientation,
        )
    {
        return Err(bad(
            "JPEG output metadata or orientation verification failed",
        ));
    }
    if let Some(exif) = photo.exif.as_ref() {
        let extracted = crate::process_runner::run_tool_binary(
            tools.decoder,
            &[
                stage.path().as_os_str().into(),
                "-".into(),
                "--output_format=exif".into(),
                "--num_threads=1".into(),
            ],
            cancel,
            remaining(deadline)?,
            65533,
        )
        .map_err(io::Error::other)?;
        if !exif.matches_normalized(&extracted) {
            return Err(bad("JPEG EXIF metadata was not preserved"));
        }
    }
    let decoded = crate::process_runner::run_tool_binary(
        tools.decoder,
        &[
            stage.path().as_os_str().into(),
            "-".into(),
            "--output_format=ppm".into(),
            "--bits_per_sample=8".into(),
            "--color_space=RGB_D65_SRG_Rel_SRG".into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining(deadline)?,
        LIMIT,
    )
    .map_err(io::Error::other)?;
    let (width, height) = if info.orientation >= 5 {
        (info.height, info.width)
    } else {
        (info.width, info.height)
    };
    check_ppm(&decoded, width.into(), height.into())?;
    snapshot.assert_unchanged(cancel)?;
    output.assert_unchanged(cancel)?;
    verified.assert_unchanged(cancel)?;
    Ok(LossyJfifStage {
        stage,
        verified,
        source: snapshot,
        _source_pin: source_pin,
        _stage_pin: stage_pin,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn real_lossy_jfif_decodes_and_never_authorizes_original_actions() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let magick = bin.join("imagemagick/magick.exe");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        if [&magick, &encoder, &decoder, &inspector]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jfif-lossy-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.jpg");
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "32x32".into(),
                "gradient:red-blue".into(),
                "-interlace".into(),
                "none".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        let id = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let run = |allow: bool, distance: f64, expected: &SourceIdentity| {
            convert(
                &source,
                &root,
                &root.join("journal"),
                Tools {
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector,
                },
                &magick,
                allow,
                distance,
                4,
                &ResourceBudget::default(),
                ResourceReserves::new(64, 128).unwrap(),
                timeout,
                &cancel,
                expected,
            )
        };
        assert!(run(false, 1.0, &id).is_err());
        assert!(run(true, 0.0, &id).is_err());
        let mut wrong = id.clone();
        wrong.sha256 = "0".repeat(64);
        assert!(run(true, 1.0, &wrong).is_err());
        let missing = root.join("missing-decoder.exe");
        assert!(convert(
            &source,
            &root,
            &root.join("journal"),
            Tools {
                encoder: &encoder,
                decoder: &missing,
                inspector: &inspector
            },
            &magick,
            true,
            1.0,
            4,
            &ResourceBudget::default(),
            ResourceReserves::new(64, 128).unwrap(),
            timeout,
            &cancel,
            &id
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), original);
        let result = run(true, 1.0, &id).unwrap();
        result.assert_unchanged(&cancel).unwrap();
        assert!(result.path().is_file());
        assert!(fs::write(&source, b"changed").is_err());
        assert!(fs::write(result.path(), b"changed").is_err());
        assert_eq!(fs::read(&source).unwrap(), original);
        let output = root.join("output.jxl");
        fs::write(&output, b"existing").unwrap();
        let staged_path = result.path().to_owned();
        assert!(
            crate::output_commit::commit_lossy_jfif(result, &source, &output, &cancel).is_err()
        );
        assert_eq!(fs::read(&output).unwrap(), b"existing");
        assert!(staged_path.is_file());
        assert_eq!(fs::read(&source).unwrap(), original);
        fs::remove_file(&output).unwrap();
        let cancelled_stage = run(true, 1.0, &id).unwrap();
        let cancelled_path = cancelled_stage.path().to_owned();
        cancel.store(true, std::sync::atomic::Ordering::Release);
        assert!(crate::output_commit::commit_lossy_jfif(
            cancelled_stage,
            &source,
            &output,
            &cancel
        )
        .is_err());
        cancel.store(false, std::sync::atomic::Ordering::Release);
        assert!(cancelled_path.is_file());
        assert!(!output.exists());
        let receipt = crate::output_commit::commit_lossy_jfif(
            run(true, 1.0, &id).unwrap(),
            &source,
            &output,
            &cancel,
        )
        .unwrap();
        let review = crate::output_commit::review_intent(&receipt.intent_path).unwrap();
        assert!(review.completion_marker_present);
        assert_eq!(
            review.intent.encoding_evidence,
            Some(crate::output_commit::EncodingEvidence::LossyPixels)
        );
        assert_eq!(receipt.destination, output);
        assert_eq!(receipt.source_bytes(), original.len() as u64);
        assert_eq!(receipt.output_bytes(), fs::metadata(&output).unwrap().len());
        assert_eq!(receipt.source_bytes(), review.intent.source_identity.size);
        assert_eq!(receipt.output_bytes(), review.intent.stage_identity.size);
        assert!(receipt.completion_path.is_file());
        assert_eq!(fs::read(&source).unwrap(), original);
        let mut malformed = original.clone();
        malformed.splice(2..2, [0xff, 0xe1, 0, 2]);
        fs::write(&source, &malformed).unwrap();
        let changed = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        assert!(run(true, 1.0, &changed).is_err());
        assert_eq!(fs::read(&source).unwrap(), malformed);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_progressive_jfif_decodes_and_never_authorizes_original_actions() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let magick = bin.join("imagemagick/magick.exe");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        if [&magick, &encoder, &decoder, &inspector]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jfif-lossy-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.jpg");
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "32x32".into(),
                "gradient:red-blue".into(),
                "-interlace".into(),
                "plane".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        assert!(crate::jpeg_inspection::inspect(&source).is_err());
        assert!(crate::jpeg_inspection::inspect_for_lossy(&source).is_ok());
        for marker in [0xe1u8, 0xe2, 0xee] {
            let mut with_metadata = original.clone();
            with_metadata.splice(2..2, [0xff, marker, 0, 2]);
            let candidate = root.join(format!("metadata-{marker}.jpg"));
            fs::write(&candidate, with_metadata).unwrap();
            assert!(crate::jpeg_inspection::inspect_for_lossy(&candidate).is_err());
        }
        let mut truncated = original.clone();
        truncated.pop();
        let candidate = root.join("truncated.jpg");
        fs::write(&candidate, truncated).unwrap();
        assert!(crate::jpeg_inspection::inspect_for_lossy(&candidate).is_err());
        let id = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let run = |allow: bool, distance: f64, expected: &SourceIdentity| {
            convert(
                &source,
                &root,
                &root.join("journal"),
                Tools {
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector,
                },
                &magick,
                allow,
                distance,
                4,
                &ResourceBudget::default(),
                ResourceReserves::new(64, 128).unwrap(),
                timeout,
                &cancel,
                expected,
            )
        };
        assert!(run(false, 1.0, &id).is_err());
        assert!(run(true, 0.0, &id).is_err());
        let mut wrong = id.clone();
        wrong.sha256 = "0".repeat(64);
        assert!(run(true, 1.0, &wrong).is_err());
        let missing = root.join("missing-decoder.exe");
        assert!(convert(
            &source,
            &root,
            &root.join("journal"),
            Tools {
                encoder: &encoder,
                decoder: &missing,
                inspector: &inspector
            },
            &magick,
            true,
            1.0,
            4,
            &ResourceBudget::default(),
            ResourceReserves::new(64, 128).unwrap(),
            timeout,
            &cancel,
            &id
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), original);
        let result = run(true, 1.0, &id).unwrap();
        result.assert_unchanged(&cancel).unwrap();
        assert!(result.path().is_file());
        assert!(fs::write(&source, b"changed").is_err());
        assert!(fs::write(result.path(), b"changed").is_err());
        assert_eq!(fs::read(&source).unwrap(), original);
        let output = root.join("output.jxl");
        fs::write(&output, b"existing").unwrap();
        let staged_path = result.path().to_owned();
        assert!(
            crate::output_commit::commit_lossy_jfif(result, &source, &output, &cancel).is_err()
        );
        assert_eq!(fs::read(&output).unwrap(), b"existing");
        assert!(staged_path.is_file());
        assert_eq!(fs::read(&source).unwrap(), original);
        fs::remove_file(&output).unwrap();
        let cancelled_stage = run(true, 1.0, &id).unwrap();
        let cancelled_path = cancelled_stage.path().to_owned();
        cancel.store(true, std::sync::atomic::Ordering::Release);
        assert!(crate::output_commit::commit_lossy_jfif(
            cancelled_stage,
            &source,
            &output,
            &cancel
        )
        .is_err());
        cancel.store(false, std::sync::atomic::Ordering::Release);
        assert!(cancelled_path.is_file());
        assert!(!output.exists());
        let receipt = crate::output_commit::commit_lossy_jfif(
            run(true, 1.0, &id).unwrap(),
            &source,
            &output,
            &cancel,
        )
        .unwrap();
        let review = crate::output_commit::review_intent(&receipt.intent_path).unwrap();
        assert!(review.completion_marker_present);
        assert_eq!(
            review.intent.encoding_evidence,
            Some(crate::output_commit::EncodingEvidence::LossyPixels)
        );
        assert_eq!(receipt.destination, output);
        assert_eq!(receipt.source_bytes(), original.len() as u64);
        assert_eq!(receipt.output_bytes(), fs::metadata(&output).unwrap().len());
        assert_eq!(receipt.source_bytes(), review.intent.source_identity.size);
        assert_eq!(receipt.output_bytes(), review.intent.stage_identity.size);
        assert!(receipt.completion_path.is_file());
        assert_eq!(fs::read(&source).unwrap(), original);
        let mut malformed = original.clone();
        malformed.splice(2..2, [0xff, 0xe1, 0, 2]);
        fs::write(&source, &malformed).unwrap();
        let changed = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        assert!(run(true, 1.0, &changed).is_err());
        assert_eq!(fs::read(&source).unwrap(), malformed);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_exif_orientation_and_srgb_icc_are_verified_with_original_retained() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (magick, encoder, decoder, inspector, profile) = (
            bin.join("imagemagick/magick.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
            bin.join("imagemagick/sRGB.icc"),
        );
        if [&magick, &encoder, &decoder, &inspector, &profile]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jfif-photo-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        for orientation in [2u8, 6] {
            let source = root.join(format!("source-{orientation}.jpg"));
            let output = root.join(format!("output-{orientation}.jxl"));
            crate::process_runner::run_tool(
                &magick,
                &[
                    "-size".into(),
                    "13x7".into(),
                    "gradient:red-blue".into(),
                    "-profile".into(),
                    profile.as_os_str().into(),
                    source.as_os_str().into(),
                ],
                &cancel,
                timeout,
            )
            .unwrap();
            let exif = [
                b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".as_slice(),
                &[0, orientation, 0, 0, 0, 0, 0, 0],
            ]
            .concat();
            let mut bytes = fs::read(&source).unwrap();
            let mut segment = vec![0xff, 0xe1];
            segment.extend(((exif.len() + 2) as u16).to_be_bytes());
            segment.extend(exif);
            bytes.splice(2..2, segment);
            fs::write(&source, &bytes).unwrap();
            let id = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
            let stage = convert(
                &source,
                &root,
                &root.join("journal"),
                Tools {
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector,
                },
                &magick,
                true,
                1.0,
                4,
                &ResourceBudget::default(),
                ResourceReserves::new(64, 128).unwrap(),
                timeout,
                &cancel,
                &id,
            )
            .unwrap();
            let receipt =
                crate::output_commit::commit_lossy_jfif(stage, &source, &output, &cancel).unwrap();
            assert!(receipt.completion_path.is_file());
            assert_eq!(fs::read(&source).unwrap(), bytes);
        }
        fs::remove_dir_all(root).unwrap();
    }
}
