//! JPEG pixel re-encoding with metadata checks and streamed RGB verification for comparison.
//! The returned stage is not a publication or original-action capability.
use crate::{
    encoder_arguments::{encoder_arguments, EncoderSettings, OutputBitDepth},
    output_transaction::{StagedOutput, VerifiedStage},
    pixel_conversion::Tools,
    resource_estimate::{JobResources, ResourceBudget},
    resource_monitor::{live_probe, monitored, probe_resources, ResourceReserves},
    source_identity::{SourceIdentity, SourceSnapshot},
    verification::{verify_original_eligibility, SourceInfo},
};
use sha2::Digest;
use std::{
    io,
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
const LIMIT: usize = 64 * 1024 * 1024;
fn dimensions(source: &Path) -> io::Result<crate::resource_estimate::ImageDimensions> {
    let frame = crate::jpeg_metadata::inspect(std::fs::File::open(source)?)?;
    Ok(crate::resource_estimate::ImageDimensions {
        width: frame.width.into(),
        height: frame.height.into(),
        frames: 1,
    })
}
fn color_conversion_stderr_is_safe(stderr: &str) -> bool {
    // ImageMagick can warn about malformed XMP that is being discarded. Do
    // not allow any color/profile warning, unknown warning, or truncated log.
    stderr.len() < 16_000 && stderr.lines().all(|line| {
        let line = line.trim();
        line.is_empty() || line == "magick.exe: ParseError missing > @ warning/xml-tree.c/NewXMLTree/1817."
    })
}
pub struct LossyJfifStage {
    stage: StagedOutput,
    verified: VerifiedStage,
    source: SourceSnapshot,
    ancillary_metadata: bool,
    normalized_color: bool,
    pixel_lossless: bool,
    _source_pin: crate::source_identity::ReadPin,
    _stage_pin: crate::source_identity::ReadPin,
}
pub(crate) struct FallbackPlan<'a> {
    pub base: &'a Path,
    pub checkpoint: &'a crate::checkpoint::QueueCheckpoint,
    pub id: &'a str,
    pub rename_new: bool,
}

pub(crate) async fn execute(
    job: crate::raster_batch::RasterJob,
    control: &crate::batch_scheduler::BatchControl,
    cancel: &AtomicBool,
    tools: &Tools<'_>,
    timeout: Duration,
    encoding: &EncoderSettings,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    failure: &std::sync::Mutex<Option<String>>,
    retry: Option<crate::output_commit::RenameRetry<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
    mut comparison: Option<&mut crate::near_comparison::Comparison<'_>>,
    transcode: Option<&mut crate::near_comparison::Comparison<'_>>,
    fallback: Option<FallbackPlan<'_>>,
) -> crate::checkpointed_batch::Outcome<crate::mixed_batch::MixedReceipt, io::Error> {
    use crate::checkpointed_batch::Outcome;
    use crate::near_comparison::{Candidate, Winner};
    use serde_json::json;
    use std::sync::atomic::Ordering;
    let (distance, effort) = (encoding.distance, encoding.effort);
    let name = job
        .source
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("source")
        .to_owned();
    match crate::output_collision::should_skip(&job.destination) {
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
    let mut ancillary_metadata = false;
    let mut normalized_color = false;
    let result = async {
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
        if comparison.is_some() {
            // A lossless encoding after an ICC-to-sRGB transform is not
            // necessarily lossless with respect to the original samples.
            // Keep byte-exact JPEG comparison available, but don't advertise
            // transformed pixels as a source-pixel-lossless candidate.
            let reservation = JobResources {
                memory_bytes: 192 * 1024 * 1024,
                temporary_bytes: 0,
                output_bytes: 0,
            };
            let _inspection = budget.reserve(reservation, cancel, |needed, active| {
                probe_resources(job.destination.parent().unwrap_or_else(|| Path::new(".")), &job.journal_dir, needed, active, reserves)
            })?;
            let approved = reference_decoder.parent().ok_or_else(|| bad("Missing decoder directory"))?.join("sRGB.icc");
            if crate::jpeg_icc::inspect_photo(&job.source, &approved)?.normalize_profile {
                comparison = None;
            }
            snapshot.assert_unchanged(cancel)?;
        }
        let directory = job
            .destination
            .parent()
            .ok_or_else(|| io::Error::other("Output directory missing"))?;
        let comparing = comparison.is_some() || transcode.is_some();
        let encode = |settings: &EncoderSettings| convert_inner(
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
            settings,
            budget,
            reserves,
            timeout,
            cancel,
            &job.expected_identity,
            comparing,
        );
        let encode_transcode = || {
            let elapsed = started.elapsed();
            let remaining = timeout
                .checked_sub(elapsed)
                .filter(|v| !v.is_zero())
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::TimedOut, "JPEG conversion timed out")
                })?;
            let mut estimate = crate::resource_estimate::estimate(
                job.expected_identity.size,
                reserves.job_memory_mib(),
                Some(dimensions(&job.source)?),
            )
            .map_err(io::Error::other)?;
            // JPEG reconstruction streams through the encoder and decoder;
            // it creates no decoded scratch file or copy of the source. Keep
            // the conservative output and memory bounds without reserving
            // space for a nonexistent pixel-sized temporary file.
            estimate.temporary_bytes = 0;
            estimate.output_bytes = estimate.output_bytes.max(1024 * 1024);
            let _reservation = budget.reserve(estimate, cancel, |needed, active| {
                probe_resources(directory, &job.journal_dir, needed, active, reserves)
            })?;
            crate::pixel_conversion::convert_jpeg_lossless_with_limit(
                &job.source,
                directory,
                &job.journal_dir,
                tools.encoder,
                tools.decoder,
                cancel,
                remaining,
                &job.expected_identity,
                Some(estimate.output_bytes),
            )
        };
        let pixels = if let Some(comparison) = comparison.as_deref_mut() {
            let candidate = || {
                let mut exact = encoding.clone();
                exact.distance = 0.0;
                exact.force_vardct = true;
                exact.math_mode = "modular".into();
                exact.output_bit_depth = OutputBitDepth::Auto;
                exact.noise = false;
                encode(&exact)
            };
            comparison.encode_stages(|| encode(encoding), candidate, cancel)?
        } else { Winner::Near(encode(encoding)?) };
        let mut stage = match pixels {
            Winner::Near(stage) | Winner::Lossless(stage) => stage,
        };
        if let Some(jpeg) = transcode {
            // The pixel pair has drained and its loser has been discarded. Use
            // the smaller *measured* size, never the threshold-adjusted winner.
            let smallest = comparison.as_ref().and_then(|c| c.sizes)
                .map_or_else(|| stage.bytes(), |(a, b)| a.min(b));
            match jpeg.choose_with_baseline(stage, smallest, encode_transcode, cancel)? {
                Winner::Near(pixel) => stage = pixel,
                Winner::Lossless(converted) => {
                    let converted = jpeg.activate(converted, &job.destination, cancel)?;
                    let plan = &jpeg.plan;
                    let mut update = |old: &Path, new: &Path| plan.checkpoint.revise_active_output(plan.id, old, new);
                    let retry = plan.rename_new.then_some(crate::output_commit::RenameRetry {
                        base: plan.base, checkpoint_update: &mut update,
                    });
                    drop((_pin, snapshot));
                    let receipt = crate::output_commit::commit_verified_jpeg(
                        converted.for_publication(cancel).await?, &job.source, plan.target, cancel, retry, timestamps,
                        crate::output_commit::EncodingEvidence::JpegTranscodeComparison)?;
                    return Ok(crate::mixed_batch::MixedReceipt::JpegComparison(receipt));
                }
            }
        }
        if let Some(pixel) = comparison.filter(|c| c.won()) {
            let stage = pixel.activate(stage, &job.destination, cancel)?;
            ancillary_metadata = stage.ancillary_metadata;
            normalized_color = stage.normalized_color;
            let plan = &pixel.plan;
            let mut update = |old: &Path, new: &Path| plan.checkpoint.revise_active_output(plan.id, old, new);
            let retry = plan.rename_new.then_some(crate::output_commit::RenameRetry {
                base: plan.base, checkpoint_update: &mut update,
            });
            drop((_pin, snapshot));
            let receipt = crate::output_commit::commit_lossy_jfif_with_policy(
                stage.for_publication(cancel).await?, &job.source, plan.target, cancel, retry, timestamps)?;
            return Ok(crate::mixed_batch::MixedReceipt::LossyJfif(Some(receipt)));
        }
        ancillary_metadata = stage.ancillary_metadata;
        normalized_color = stage.normalized_color;
        if let Some(plan) = fallback.filter(|_| matches!(encoding.output_bit_depth, OutputBitDepth::Auto)
            && stage.verified.identity().size > stage.source.identity.size) {
            let destination = crate::mixed_output_plan::choose(
                plan.base,
                plan.rename_new,
                &mut std::collections::HashSet::new(),
            )?;
            if !plan.rename_new && crate::output_collision::should_skip(&destination)? {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Lossless JPEG fallback output already exists",
                ));
            }
            let converted = encode_transcode()?;
            if converted.output_bytes() > job.expected_identity.size {
                return Ok(crate::mixed_batch::MixedReceipt::JpegFallback(None));
            }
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
            drop((_pin, snapshot));
            let discarded = {
                let LossyJfifStage { stage, verified, source, _source_pin, _stage_pin, .. } = stage;
                let identity = verified.identity().clone();
                stage.remember_verified(&identity);
                drop((verified, source, _source_pin, _stage_pin));
                (stage, identity)
            };
            let converted = converted.for_publication(cancel).await?;
            let mut receipt = crate::output_commit::commit_jpeg_fallback(
                converted,
                &job.source,
                &destination,
                cancel,
                retry,
                timestamps,
            )?;
            {
                let (stage, identity) = discarded;
                let retained_path = stage.path().to_owned();
                if crate::iff_preview_cleanup::candidate(&stage, &identity).is_err() {
                    receipt.retained_stage = Some(retained_path);
                }
            }
            Ok(crate::mixed_batch::MixedReceipt::JpegFallback(Some(
                receipt,
            )))
        } else {
            drop((_pin, snapshot));
            let stage = stage.for_publication(cancel).await?;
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
    }.await;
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
        Ok(crate::mixed_batch::MixedReceipt::JpegComparison(receipt)) => {
            let destination = receipt.destination.clone();
            Outcome::Success {
                value: crate::mixed_batch::MixedReceipt::JpegComparison(receipt),
                record: json!({"name":name,"status":"success","outputPath":destination,"encoding":"jpeg-transcode","effort":7,"requestedDistance":distance,"requestedEffort":effort,"fallback":false,"message":"Selected verified byte-exact JPEG transcode within the configured size limit. Original kept.","originalAction":"kept"}),
            }
        }
        Ok(crate::mixed_batch::MixedReceipt::JpegFallback(Some(receipt))) => {
            let destination = receipt.destination.clone();
            let retained_stage = receipt.retained_stage.clone();
            Outcome::Success {
                value: crate::mixed_batch::MixedReceipt::JpegFallback(Some(receipt)),
                record: json!({"name":name,"status":"success","outputPath":destination,"encoding":"jpeg-transcode","effort":7,"requestedDistance":distance,"requestedEffort":effort,"fallback":true,"message":"Re-encoded output was larger than the original. Verified byte-exact JPEG reconstruction using lossless fallback. Original kept.","retainedTemporary":retained_stage,"originalAction":"kept"}),
            }
        }
        Ok(crate::mixed_batch::MixedReceipt::JpegFallback(None)) => Outcome::Skipped {
            value: crate::mixed_batch::MixedReceipt::JpegFallback(None),
            record: json!({"name":name,"status":"skipped","message":"Re-encoded and lossless JPEG XL outputs were both larger than the original; original kept."}),
        },
        Ok(crate::mixed_batch::MixedReceipt::LossyJfif(Some(receipt))) => {
            let destination = receipt.destination.clone();
            Outcome::Success {
                value: crate::mixed_batch::MixedReceipt::LossyJfif(Some(receipt)),
                record: json!({"name":name,"status":"success","outputPath":destination,"encoding":"lossy-jfif","distance":distance,"effort":effort,"outputBitDepth":match encoding.output_bit_depth { OutputBitDepth::Auto => json!("auto"), OutputBitDepth::Bits(bits) => json!(bits) },"sourceColor":if normalized_color { "ICC converted to sRGB" } else { "sRGB-assumed" },"originalAction":"kept","message":if normalized_color { "JPEG color profile converted to sRGB; metadata may not be preserved. Original kept." } else if ancillary_metadata { "Some JPEG metadata may not be preserved; original kept." } else { "Re-encoded JPEG pixels; original kept." }}),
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
impl crate::near_comparison::Candidate for LossyJfifStage {
    fn bytes(&self) -> u64 { self.verified.identity().size }
    fn discard_candidate(self) -> io::Result<()> {
        let Self { stage, verified, _stage_pin, .. } = self;
        drop(_stage_pin);
        crate::near_comparison::discard(stage, verified)
    }
}
impl LossyJfifStage {
    pub(crate) fn pixel_lossless(&self) -> bool { self.pixel_lossless }
    pub(crate) fn has_ancillary_metadata(&self) -> bool { self.ancillary_metadata }
    pub(crate) async fn for_publication(self, cancel: &AtomicBool) -> io::Result<Self> {
        let Self {stage, verified, source, ancillary_metadata, normalized_color, pixel_lossless, _source_pin, _stage_pin, } = self;
        drop((_source_pin, _stage_pin));
        let (stage, verified, source) = crate::publication_phase::Detached::new(stage, verified, source).resume(cancel).await?;
        let _source_pin = source.pin_read_only(cancel)?;
        let stage_snapshot = SourceSnapshot::capture_output(stage.path(), cancel)?;
        if !crate::source_identity::same_verified_output(&stage_snapshot.identity, verified.identity()) {
            return Err(io::Error::other("JXL stage changed before it could be pinned"));
        }
        let _stage_pin = stage_snapshot.pin_read_only(cancel)?;
        Ok(Self {stage, verified, source, ancillary_metadata, normalized_color, pixel_lossless, _source_pin, _stage_pin, })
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
            ancillary_metadata: _,
            normalized_color: _,
            pixel_lossless: _,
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
// Validate the header and byte count without allocating an entire RGB raster.
struct SampleSink<'a> {
    header: &'a [u8],
    samples: u64,
    digest: Option<sha2::Sha256>,
}
impl io::Write for SampleSink<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = bytes.len().min(self.header.len());
        if bytes[..count] != self.header[..count] {
            return Err(io::Error::other(
                "Unexpected decoded JPEG dimensions or PPM header",
            ));
        }
        self.header = &self.header[count..];
        if let Some(digest) = &mut self.digest {
            sha2::Digest::update(digest, &bytes[count..]);
        }
        self.samples += (bytes.len() - count) as u64;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl SampleSink<'_> {
    fn finish(self, expected: u64) -> io::Result<Option<[u8; 32]>> {
        if !self.header.is_empty() || self.samples != expected {
            return Err(bad("Unexpected decoded JPEG sample count"));
        }
        Ok(self.digest.map(|hash| sha2::Digest::finalize(hash).into()))
    }
}

fn standard_encoding(distance: f64, effort: u8) -> EncoderSettings {
    let mut encoding = crate::pixel_conversion::PngEncoding::default().encoder().clone();
    encoding.distance = distance;
    encoding.effort = effort;
    encoding.force_vardct = true;
    encoding.math_mode = "vardct".into();
    encoding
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
    let encoding = standard_encoding(distance, effort);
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
                &encoding,
                budget,
                reserves,
                timeout,
                child,
                expected,
                false,
            )
        },
    )
}
fn convert_inner(
    source: &Path,
    destination_dir: &Path,
    journal: &Path,
    tools: Tools<'_>,
    reference_decoder: &Path,
    explicit_srgb: bool,
    encoding: &EncoderSettings,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    timeout: Duration,
    cancel: &AtomicBool,
    expected: &SourceIdentity,
    comparing: bool,
) -> io::Result<LossyJfifStage> {
    let pixel_lossless = comparing && encoding.distance == 0.0 && encoding.math_mode == "modular"
        && matches!(encoding.output_bit_depth, OutputBitDepth::Auto) && encoding.force_vardct && !encoding.noise;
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
        || !(1..=9).contains(&encoding.effort)
        || (!pixel_lossless && (!(0.1..=5.0).contains(&encoding.distance) || encoding.math_mode != "vardct"))
        || (!encoding.force_vardct && matches!(encoding.output_bit_depth, OutputBitDepth::Auto))
        || timeout.is_zero()
    {
        return Err(bad("Unsupported lossy JFIF request"));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| bad("Invalid deadline"))?;
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if &snapshot.identity != expected {
        return Err(bad("JPEG source changed since acceptance"));
    }
    let source_pin = snapshot.pin_read_only(cancel)?;
    let frame = dimensions(source)?;
    let pixels = frame.width * frame.height;
    if pixels > crate::jpeg_icc::MAX_LOSSY_PIXELS {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "JPEG dimensions exceed the re-encoding limit",
        ));
    }
    let estimate = JobResources {
        memory_bytes: (768u64.max(reserves.job_memory_mib()) * 1024 * 1024)
            .max(pixels * 64 + 384 * 1024 * 1024),
        temporary_bytes: 0,
        output_bytes: crate::near_comparison::output_budget(LIMIT as u64, comparing),
    };
    let _reservation = budget.reserve(estimate, cancel, |needed, active| {
        probe_resources(destination_dir, journal, needed, active, reserves)
    })?;
    let approved_srgb = reference_decoder
        .parent()
        .ok_or_else(|| bad("Missing decoder directory"))?
        .join("sRGB.icc");
    let photo = crate::jpeg_icc::inspect_photo(source, &approved_srgb).map_err(|error| {
        if error.kind() != io::ErrorKind::InvalidData {
            return error;
        }
        io::Error::new(
            io::ErrorKind::Unsupported,
            format!("JFIF layout or metadata needs review: {error}"),
        )
    })?;
    let info = &photo.frame;
    if pixel_lossless && photo.normalize_profile {
        return Err(io::Error::new(io::ErrorKind::Unsupported,
            "Pixel lossless comparison is unavailable after JPEG color-profile conversion"));
    }
    if u64::from(info.width) != frame.width || u64::from(info.height) != frame.height {
        return Err(bad("JPEG dimensions changed during inspection"));
    }
    let samples = pixels * 3;
    let mut rgb = SampleSink {
        header: &[],
        samples: 0,
        digest: pixel_lossless.then(sha2::Sha256::new),
    };
    let mut reference_args: Vec<std::ffi::OsString> = vec![
            // A malformed or incompatible embedded ICC can otherwise emit a
            // warning while ImageMagick exits successfully with unconverted pixels.
            "-regard-warnings".into(),
            "-limit".into(),
            "thread".into(),
            "1".into(),
            "-limit".into(),
            "memory".into(),
            "1GiB".into(),
            "-limit".into(),
            "map".into(),
            "2GiB".into(),
            "-limit".into(),
            "disk".into(),
            "0".into(),
            // A filename supplied to ImageMagick can be interpreted as a
            // format or frame expression. Read the pinned source via stdin.
            "JPEG:-".into(),
            "-auto-orient".into(),
    ];
    if photo.normalize_profile {
        reference_args.push("-profile".into());
        reference_args.push(approved_srgb.as_os_str().into());
        // The pixels have been oriented and color-managed. Do not copy the
        // old orientation or profile into the normalized intermediate.
        reference_args.push("-strip".into());
    }
    reference_args.extend([
            "-colorspace".into(),
            "sRGB".into(),
            "-depth".into(),
            "8".into(),
    ]);
    let mut rgb_args = reference_args.clone();
    rgb_args.push("RGB:-".into());
    let reference_stderr = crate::stage_process::run_to_sink_limited_with_input(
        reference_decoder,
        &rgb_args,
        &mut rgb,
        samples,
        cancel,
        remaining(deadline)?,
        estimate.memory_bytes as usize,
        std::process::Stdio::from(std::fs::File::open(source)?),
    )
    .map_err(io::Error::other)?;
    if photo.normalize_profile && !color_conversion_stderr_is_safe(&reference_stderr) {
        return Err(bad("JPEG color profile could not be converted reliably"));
    }
    let reference_digest = rgb.finish(samples)?;
    snapshot.assert_unchanged(cancel)?;
    let stage = crate::batch_staging::create_jxl(destination_dir, journal)?;
    let mut encoded_digest = None;
    if photo.normalize_profile {
        let mut png_args = reference_args;
        png_args.push("PNG:-".into());
        let (png, stderr) = crate::process_runner::run_raster_binary_limited(
            reference_decoder, &png_args, cancel, remaining(deadline)?, LIMIT,
            estimate.memory_bytes as usize, Some(std::fs::File::open(source)?),
        ).map_err(io::Error::other)?;
        if !color_conversion_stderr_is_safe(&stderr) {
            return Err(bad("JPEG color profile could not be converted reliably"));
        }
        let args = encoder_arguments(Path::new("-"), Path::new("-"), encoding, 1, false)
            .into_iter().map(Into::into).collect::<Vec<_>>();
        crate::stage_process::encode_from_png(tools.encoder, &args, &png, &stage,
            LIMIT as u64, cancel, remaining(deadline)?).map_err(io::Error::other)?;
    } else {
        let args = encoder_arguments(source, Path::new("-"), encoding, 1, false)
            .into_iter().map(Into::into).collect::<Vec<_>>();
        let encoded = crate::process_runner::run_png_verification_binary(
            tools.encoder, &args, cancel, remaining(deadline)?, LIMIT,
        ).map_err(io::Error::other)?;
        use sha2::{Digest, Sha256};
        encoded_digest = Some(format!("{:x}", Sha256::digest(&encoded)));
        let mut writer = stage.begin_stream(LIMIT as u64, cancel)?;
        writer.write_chunk(&encoded, cancel)?;
        writer.finish(cancel)?;
    }
    let verified = stage.capture_after_encoding(cancel)?;
    if encoded_digest.is_some_and(|digest| verified.identity().sha256 != digest) {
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
    let normalized_orientation = if photo.normalize_profile { 1 } else { info.orientation };
    let (normalized_width, normalized_height) = if photo.normalize_profile && info.orientation >= 5 {
        (info.height, info.width)
    } else {
        (info.width, info.height)
    };
    let declared = SourceInfo {
        width: normalized_width.into(),
        height: normalized_height.into(),
        orientation: normalized_orientation,
        frames: 1,
        depth: 8,
        has_alpha: false,
        alpha_proven_opaque: true,
        colorspace: "sRGB".into(),
        profiles: vec![],
        source_srgb_proven: true,
    };
    let mut matched_profile = false;
    if let Some(icc) = photo.icc.as_ref().filter(|_| !photo.normalize_profile) {
        let profile_check = crate::jpeg_icc::verify_jxl_profile(
            stage.path(),
            reference_decoder,
            icc,
            pixels,
            cancel,
            remaining(deadline)?,
        );
        if profile_check.is_ok() {
            matched_profile = true;
        } else if photo.windows_srgb && profile_check.as_ref().err().is_some_and(|error| error.kind() == io::ErrorKind::InvalidData) {
            // cjxl may encode this known ICC as enumerated sRGB instead of
            // retaining its bytes. Require the matching rendering intent too.
            let expected = if icc.bytes()[67] == 1 { "Relative" } else { "Perceptual" };
            let intents: Vec<_> = report.stdout.lines().chain(report.stderr.lines())
                .filter_map(|line| line.trim().strip_prefix("Rendering intent:").map(str::trim))
                .collect();
            if intents.as_slice() != [expected] { profile_check?; }
        } else {
            profile_check?;
        }
    }
    let verify = if matched_profile {
        crate::verification::verify_with_matched_srgb_profile
    } else {
        verify_original_eligibility
    };
    let output_depth = encoding.output_bit_depth.resolve(8);
    let report = format!("{}\n{}", report.stdout, report.stderr);
    crate::verification::verify_high_depth(&report, output_depth, None).map_err(bad)?;
    let metadata = verify(
        Some(&declared),
        Some(output_depth),
        true,
        Some(&report),
    );
    if !metadata.verified
        || !crate::verification::verify_exact_orientation(
            &report,
            normalized_orientation,
        )
    {
        return Err(bad(
            "JPEG output metadata or orientation verification failed",
        ));
    }
    if let Some(exif) = photo.exif.as_ref().filter(|_| !photo.normalize_profile) {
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
    let (width, height) = if info.orientation >= 5 {
        (info.height, info.width)
    } else {
        (info.width, info.height)
    };
    let max_sample = (1u32 << output_depth) - 1;
    let header = format!("P6\n{width} {height}\n{max_sample}\n");
    let decoded_bytes = samples * u64::from(output_depth.div_ceil(8));
    let mut decoded = SampleSink {
        header: header.as_bytes(),
        samples: 0,
        digest: pixel_lossless.then(sha2::Sha256::new),
    };
    let mut decode_args = vec![
        stage.path().as_os_str().into(), "-".into(), "--output_format=ppm".into(),
        format!("--bits_per_sample={output_depth}").into(), "--num_threads=1".into(),
    ];
    // The embedded ICC has already been matched byte-for-byte. Converting it
    // again would alter the RGB values used for the independent exact check.
    if !pixel_lossless || photo.icc.is_none() || photo.normalize_profile {
        decode_args.push("--color_space=RGB_D65_SRG_Rel_SRG".into());
    }
    crate::stage_process::run_to_sink_limited(
        tools.decoder,
        &decode_args,
        &mut decoded,
        decoded_bytes + header.len() as u64,
        cancel,
        remaining(deadline)?,
        estimate.memory_bytes as usize,
    )
    .map_err(io::Error::other)?;
    if decoded.finish(decoded_bytes)? != reference_digest {
        return Err(bad("JPEG XL pixels differ from the independently decoded JPEG"));
    }
    snapshot.assert_unchanged(cancel)?;
    output.assert_unchanged(cancel)?;
    verified.assert_unchanged(cancel)?;
    Ok(LossyJfifStage {
        stage,
        verified,
        source: snapshot,
        ancillary_metadata: photo.ancillary_metadata,
        normalized_color: photo.normalize_profile,
        pixel_lossless,
        _source_pin: source_pin,
        _stage_pin: stage_pin,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn discarded_xmp_warning_never_masks_color_diagnostics() {
        let xml = "magick.exe: ParseError missing > @ warning/xml-tree.c/NewXMLTree/1817.";
        let cms = "magick.exe: unable to transform colorspace `-', Unsupported device class '0x6e6f7065' (#8) @ warning/profile.c/CMSExceptionHandler/644.";
        assert!(color_conversion_stderr_is_safe(""));
        assert!(color_conversion_stderr_is_safe(&format!("{xml}\r\n{xml}\r\n")));
        for diagnostic in [
            format!("{xml}\r\n{cms}"),
            format!("{cms}\n{xml}"),
            format!("{xml} {cms}"),
            format!("{xml}\nunknown warning"),
            format!("{xml:16000}"),
        ] {
            assert!(!color_conversion_stderr_is_safe(&diagnostic));
        }
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires an explicitly selected JPEG source"]
    fn selected_jpeg_converts_with_metadata_verification() {
        let source = std::path::PathBuf::from(std::env::var_os("JXL_TEST_JPEG").expect("JPEG source"));
        let root = std::env::temp_dir().join(format!("jfif-selected-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let photo = crate::jpeg_icc::inspect_photo(&source, &bin.join("imagemagick/sRGB.icc")).expect("JPEG inspection");
        let cancel = AtomicBool::new(false);
        let id = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let result = convert(&source, &root, &root.join("journal"), Tools {
            encoder: &bin.join("cjxl.exe"), decoder: &bin.join("djxl.exe"),
            inspector: &bin.join("jxlinfo.exe"),
        }, &bin.join("imagemagick/magick.exe"), true, 1.0, 7,
            &ResourceBudget::default(), ResourceReserves::new(64, 128).unwrap(),
            Duration::from_secs(120), &cancel, &id);
        assert!(result.is_ok(), "conversion failed: {:?}", result.err());
        if photo.normalize_profile {
            let mut lossless = standard_encoding(0.0, 7);
            lossless.math_mode = "modular".into();
            lossless.force_vardct = true;
            let result = convert_inner(&source, &root, &root.join("journal"), Tools {
                encoder: &bin.join("cjxl.exe"), decoder: &bin.join("djxl.exe"), inspector: &bin.join("jxlinfo.exe"),
            }, &bin.join("imagemagick/magick.exe"), true, &lossless, &ResourceBudget::default(),
                ResourceReserves::new(64, 128).unwrap(), Duration::from_secs(120), &cancel, &id, true);
            assert!(matches!(result, Err(ref error) if error.kind() == io::ErrorKind::Unsupported),
                "normalized colors must not be reported as source-pixel lossless");
        }
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires explicitly selected read-only sources and empty destination"]
    fn real_dropbox_batch_stages_then_publishes_without_source_copies() {
        use crate::{batch_scheduler::{BatchControl, BatchEvent, JobResult}, checkpoint::{Checkpoint, QueueCheckpoint, QueueState}, checkpointed_batch::{self, Completed}, mixed_batch::MixedReceipt};
        use std::{collections::BTreeMap, sync::Mutex};
        let source_dir = std::path::PathBuf::from(std::env::var_os("JXL_TEST_REAL_SOURCE_DIR").expect("source directory"));
        let destination = std::path::PathBuf::from(std::env::var_os("JXL_TEST_DEST_DIR").expect("destination"));
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let local = std::env::temp_dir().join(format!("jxl-real-multi-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&local).unwrap();
        let mut sources: Vec<_> = fs::read_dir(&source_dir).unwrap().map(|entry| entry.unwrap().path())
            .filter(|path| path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("blaze maddox - ") && n.ends_with(" (upscaled).jpg"))).collect();
        sources.sort();
        assert_eq!(sources.len(), 15);
        let cancel = AtomicBool::new(false);
        let mut files = Vec::new();
        let mut states = BTreeMap::new();
        let mut identities = BTreeMap::new();
        let mut items = Vec::new();
        let mut expected_sources = Vec::new();
        for (index, source) in sources.iter().enumerate() {
            let id = uuid::Uuid::new_v4().to_string();
            let expected = SourceSnapshot::capture(source, &cancel).unwrap().identity;
            expected_sources.push(expected.clone());
            let requested = destination.join(format!("fixture-{index:02} [d1-5 e5].jxl"));
            files.push(serde_json::json!({"id":id,"path":source,"plannedOutput":requested}));
            states.insert(id.clone(), QueueState::Pending);
            identities.insert(id.clone(), serde_json::to_value(&expected).unwrap());
            items.push((id.clone(), crate::raster_batch::RasterJob { id, source:source.clone(), destination:requested, expected_identity:expected, journal_dir:local.join("journal"), kind:crate::raster_batch::RasterKind::Jfif { reference_decoder:bin.join("imagemagick/magick.exe") } }));
        }
        let checkpoint = QueueCheckpoint::new(local.join("checkpoint.json"));
        checkpoint.begin(Checkpoint {version:1, settings:serde_json::json!({}), files, states, modified:BTreeMap::new(), results:BTreeMap::new(), identities}).unwrap();
        let control = BatchControl::new();
        let budget = ResourceBudget::default();
        let failure = Mutex::new(None);
        let staging = crate::batch_staging::Batch::default();
        let tools = Tools { encoder:&bin.join("cjxl.exe"), decoder:&bin.join("djxl.exe"), inspector:&bin.join("jxlinfo.exe") };
        let helper = bin.join("remove-original.exe");
        let execute_one = async |job:crate::raster_batch::RasterJob| {
            let base = job.destination.with_file_name(job.destination.file_name().unwrap().to_string_lossy().replace("[d1-5 e5]", "[JPEG transcode e7]"));
            let id = job.id.clone();
            execute(job, &control, &cancel, &tools, Duration::from_secs(120), &standard_encoding(1.5, 5), &budget, ResourceReserves::default(), &failure, None,
                Some(crate::output_times::TimestampPolicy {helper:&helper, creation:true, modified:true, timeout:Duration::from_secs(60)}),
                None, None, Some(FallbackPlan {base:&base, checkpoint:&checkpoint, id:&id, rename_new:true})).await
        };
        let mut saw_barrier = false;
        let report = checkpointed_batch::run_phased_observed(items, 4, &control, &checkpoint,
            |job, _| { let source = job.source.clone(); staging.prepare(source, None, || crate::publication_phase::prepare(execute_one(job))) },
            |_, pending, _| crate::publication_phase::publish(pending),
            |notice| if let checkpointed_batch::CheckpointNotice::Progress(BatchEvent::Staging {completed:15,total:15}) = notice { assert_eq!(fs::read_dir(&destination).unwrap().count(), 0); saw_barrier = true; },
        ).unwrap();
        assert!(saw_barrier);
        let (mut reencoded, mut fallback, mut skipped) = (0, 0, 0);
        for (index, item) in report.items.into_iter().enumerate() {
            let output = match item {
                Some(JobResult::Success(Completed::Success(MixedReceipt::JpegFallback(Some(receipt))))) => {
                    fallback += 1;
                    assert!(crate::jpeg_reconstruction::verify(&receipt.destination, &bin.join("djxl.exe"), &expected_sources[index], &cancel, Duration::from_secs(120)).unwrap());
                    Some(receipt.destination)
                },
                Some(JobResult::Success(Completed::Success(MixedReceipt::LossyJfif(Some(receipt))))) => { reencoded += 1; Some(receipt.destination) },
                Some(JobResult::Success(Completed::Skipped(MixedReceipt::JpegFallback(None)))) => { skipped += 1; None },
                other => panic!("file {index} failed: {}", if other.is_some() {"non-success"} else {"not started"}),
            };
            assert_eq!(SourceSnapshot::capture(&sources[index], &cancel).unwrap().identity, expected_sources[index]);
            if let Some(output) = output {
                assert_eq!(output.parent(), Some(destination.as_path()));
                crate::retry::retry_locked(&cancel, || fs::remove_file(&output)).unwrap();
            }
        }
        eprintln!("Verified batch: {reencoded} pixel re-encodes, {fallback} lossless fallbacks, {skipped} skipped");
        assert!(staging.finish().is_none());
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
        fs::remove_dir_all(local).unwrap();
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires explicitly selected read-only source and empty destination"]
    fn real_dropbox_jpeg_fallback_publishes_without_source_copy() {
        use crate::{batch_scheduler::BatchControl, checkpoint::{Checkpoint, QueueCheckpoint, QueueState}, checkpointed_batch::Outcome, mixed_batch::MixedReceipt};
        use std::collections::BTreeMap;
        let source = std::path::PathBuf::from(std::env::var_os("JXL_TEST_REAL_SOURCE").expect("source"));
        let destination = std::path::PathBuf::from(std::env::var_os("JXL_TEST_DEST_DIR").expect("destination"));
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let local = std::env::temp_dir().join(format!("jxl-real-batch-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&local).unwrap();
        let cancel = AtomicBool::new(false);
        let expected = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let id = uuid::Uuid::new_v4().to_string();
        let requested = destination.join("fixture [d1-5 e5].jxl");
        let fallback = destination.join("fixture [JPEG transcode e7].jxl");
        let checkpoint = QueueCheckpoint::new(local.join("checkpoint.json"));
        checkpoint.begin(Checkpoint { version: 1, settings: serde_json::json!({}), files: vec![serde_json::json!({"id":id,"path":source,"plannedOutput":requested})], states: [(id.clone(),QueueState::Pending)].into(), modified:BTreeMap::new(), results:BTreeMap::new(), identities:BTreeMap::new() }).unwrap();
        checkpoint.set_state(&id, QueueState::Active).unwrap();
        let batch = crate::batch_staging::Batch::default();
        let outcome = batch.prepare(source.clone(), None, || crate::publication_phase::single(execute(
            crate::raster_batch::RasterJob { id:id.clone(), source:source.clone(), destination:requested.clone(), expected_identity:expected.clone(), journal_dir:local.join("journal"), kind:crate::raster_batch::RasterKind::Jfif { reference_decoder:bin.join("imagemagick/magick.exe") } },
            &BatchControl::new(), &cancel, &Tools { encoder:&bin.join("cjxl.exe"), decoder:&bin.join("djxl.exe"), inspector:&bin.join("jxlinfo.exe") }, Duration::from_secs(120), &standard_encoding(1.5, 5),
            &ResourceBudget::default(), ResourceReserves::default(), &std::sync::Mutex::new(None), None,
            Some(crate::output_times::TimestampPolicy { helper:&bin.join("remove-original.exe"), creation:true, modified:true, timeout:Duration::from_secs(60) }),
            None, None, Some(FallbackPlan { base:&fallback, checkpoint:&checkpoint, id:&id, rename_new:true }),
        )));
        let output = match outcome {
            Outcome::Success { value:MixedReceipt::JpegFallback(Some(receipt)), .. } => {
                assert!(crate::jpeg_reconstruction::verify(&receipt.destination, &bin.join("djxl.exe"), &expected, &cancel, Duration::from_secs(120)).unwrap());
                Some(receipt.destination)
            }
            Outcome::Success { value:MixedReceipt::LossyJfif(Some(receipt)), .. } => {
                eprintln!("Verified result: pixel re-encode");
                Some(receipt.destination)
            },
            Outcome::Skipped { .. } => None,
            Outcome::Failure { error, .. } | Outcome::Fatal(error) => panic!("conversion failed: {error}"),
            _ => panic!("unexpected conversion outcome"),
        };
        assert_eq!(SourceSnapshot::capture(&source, &cancel).unwrap().identity, expected);
        drop(batch);
        if let Some(output) = output {
            assert_eq!(output.parent(), Some(destination.as_path()));
            crate::retry::retry_locked(&cancel, || fs::remove_file(&output)).unwrap();
        }
        fs::remove_dir_all(local).unwrap();
    }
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
        let special_source = root.join("2016-10-10_17-06-31_%pn [test].jpg");
        fs::rename(&source, &special_source).unwrap();
        let source = special_source;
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
        let mut advanced = standard_encoding(1.0, 4);
        advanced.force_vardct = false;
        advanced.output_bit_depth = OutputBitDepth::Bits(10);
        advanced.progressive = true;
        advanced.group_order = "scanline".into();
        advanced.faster_decoding = 1;
        advanced.buffering = "full".into();
        let stage = convert_inner(
            &source, &root, &root.join("journal"),
            Tools { encoder: &encoder, decoder: &decoder, inspector: &inspector },
            &magick, true, &advanced, &ResourceBudget::default(),
            ResourceReserves::new(64, 128).unwrap(), timeout, &cancel, &id, false,
        ).unwrap();
        stage.assert_unchanged(&cancel).unwrap();
        let stage_path = stage.path().to_owned();
        drop(stage);
        fs::remove_file(stage_path).unwrap();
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
    #[cfg(windows)]
    #[test]
    fn successful_decoder_exit_with_icc_warning_cannot_publish_unconverted_pixels() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let magick = bin.join("imagemagick/magick.exe");
        let profile = bin.join("imagemagick/sRGB.icc");
        let root = std::env::temp_dir().join(format!("jfif-icc-warning-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("bad-class.jpg");
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(), "13x7".into(), "gradient:red-blue".into(),
                "-profile".into(), profile.as_os_str().into(), source.as_os_str().into(),
            ],
            &cancel,
            timeout,
        ).unwrap();
        let mut bytes = fs::read(&source).unwrap();
        let app2 = bytes.windows(12).position(|v| v == b"ICC_PROFILE\0").unwrap();
        // Preserve the APP2 framing, RGB space, tag table and length. Only the
        // device class is invalid, so the CMS must reject the transformation.
        let class = app2 + 14 + 12;
        bytes[class..class + 4].copy_from_slice(b"nope");
        fs::write(&source, &bytes).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        assert!(crate::jpeg_icc::inspect_photo(&source, &profile).unwrap().normalize_profile);

        // The bundled decoder produces a full frame and exits successfully,
        // even with -regard-warnings. Its diagnostics are the only failure signal.
        let (pixels, stderr) = crate::process_runner::run_raster_binary_limited(
            &magick,
            &[
                "-regard-warnings".into(), "JPEG:-".into(), "-auto-orient".into(),
                "-profile".into(), profile.as_os_str().into(), "-strip".into(),
                "-colorspace".into(), "sRGB".into(), "-depth".into(), "8".into(), "RGB:-".into(),
            ],
            &cancel, timeout, 13 * 7 * 3, 768 * 1024 * 1024, Some(fs::File::open(&source).unwrap()),
        ).unwrap();
        assert_eq!(pixels.len(), 13 * 7 * 3);
        assert!(stderr.contains("Unsupported device class"), "{stderr}");
        let result = convert(
            &source, &root, &root.join("journal"),
            Tools {
                encoder: &bin.join("cjxl.exe"), decoder: &bin.join("djxl.exe"),
                inspector: &bin.join("jxlinfo.exe"),
            },
            &magick, true, 1.0, 4, &ResourceBudget::default(),
            ResourceReserves::new(64, 128).unwrap(), timeout, &cancel, &snapshot.identity,
        );
        let error = result.err().expect("unconverted RGB samples must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "JPEG color profile could not be converted reliably");
        snapshot.assert_unchanged(&cancel).unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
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
