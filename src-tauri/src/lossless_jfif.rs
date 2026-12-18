//! Verified pixel-lossless JPEG conversion with byte-exact transcode fallback.
use crate::{
    batch_scheduler::BatchControl,
    checkpointed_batch::Outcome,
    jfif_lossy::FallbackPlan,
    mixed_batch::MixedReceipt,
    output_commit::{self, RenameRetry},
    pixel_conversion::{self, Tools},
    raster_batch::{RasterJob, RasterKind},
    resource_estimate::{self, ImageDimensions, ResourceBudget},
    resource_monitor::{self, ResourceReserves},
    source_identity::SourceSnapshot,
};
use serde_json::json;
use std::{
    io,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

pub(crate) async fn execute(
    job: RasterJob,
    control: &BatchControl,
    cancel: &AtomicBool,
    tools: &Tools<'_>,
    timeout: Duration,
    effort: u8,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    failure: &Mutex<Option<String>>,
    retry: Option<RenameRetry<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
    fallback: FallbackPlan<'_>,
) -> Outcome<MixedReceipt, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("source")
        .to_owned();
    match crate::output_collision::should_skip(&job.destination) {
        Ok(true) if retry.is_none() => {
            return Outcome::Skipped {
                value: MixedReceipt::Raster(None),
                record: json!({"name":name,"status":"skipped","outputPath":job.destination,"message":"Output already exists"}),
            }
        }
        Err(error) => {
            return Outcome::Failure {
                record: json!({"name":name,"status":"error","message":error.to_string()}),
                error,
            }
        }
        _ => {}
    }
    let checkpoint_failed = AtomicBool::new(false);
    let started = Instant::now();
    let mut pixel_unavailable = false;
    let result = async {
        if control.is_cancelled() || cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        let source = SourceSnapshot::capture(&job.source, cancel)?;
        if source.identity != job.expected_identity {
            return Err(io::Error::other("Source changed since batch acceptance"));
        }
        let source_pin = source.pin_read_only(cancel)?;
        let RasterKind::Jfif { reference_decoder } = &job.kind else {
            return Err(io::Error::other("JPEG reference decoder missing"));
        };
        let directory = job
            .destination
            .parent()
            .ok_or_else(|| io::Error::other("Output directory missing"))?;
        let probe = |needed, active| {
            resource_monitor::probe_resources(directory, &job.journal_dir, needed, active, reserves)
        };
        let preliminary = resource_estimate::estimate(
            job.expected_identity.size,
            reserves.job_memory_mib(),
            None,
        )
        .map_err(io::Error::other)?;
        let reservation = budget.reserve(preliminary, cancel, probe)?;
        let dimensions = match crate::jpeg_inspection::inspect(&job.source) {
            Ok(image) => {
                pixel_unavailable =
                    u64::from(image.width) * u64::from(image.height) > 4 * 1024 * 1024;
                ImageDimensions {
                    width: image.width.into(),
                    height: image.height.into(),
                    frames: 1,
                }
            }
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                pixel_unavailable = true;
                let frame = crate::jpeg_metadata::inspect(std::fs::File::open(&job.source)?)?;
                ImageDimensions {
                    width: frame.width.into(),
                    height: frame.height.into(),
                    frames: 1,
                }
            }
            Err(error) => return Err(error),
        };
        source.assert_unchanged(cancel)?;
        drop(reservation);
        let mut estimate = resource_estimate::estimate(
            job.expected_identity.size,
            reserves.job_memory_mib(),
            Some(dimensions),
        )
        .map_err(io::Error::other)?;
        estimate.output_bytes = estimate.output_bytes.max(1024 * 1024);
        if !pixel_unavailable {
            let reservation = budget.reserve(estimate, cancel, probe)?;
            let converted = pixel_conversion::convert_jfif_pixels_with_limit(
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
                cancel,
                timeout,
                &job.expected_identity,
                effort,
                Some(estimate.output_bytes),
            )?;
            if control.is_cancelled() || cancel.load(Ordering::Relaxed) {
                converted.discard()?;
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Batch cancelled",
                ));
            }
            if converted.output_bytes() <= job.expected_identity.size {
                drop(reservation);
                drop((source_pin, source));
                let converted = converted.for_publication(cancel).await?;
                let receipt = output_commit::commit_png_with_policy(
                    converted,
                    &job.source,
                    &job.destination,
                    cancel,
                    retry,
                    timestamps,
                )?;
                return Ok(MixedReceipt::Raster(Some(receipt)));
            }
            converted.discard()?;
            drop(reservation);
        }
        source.assert_unchanged(cancel)?;
        let destination = crate::mixed_output_plan::choose(
            fallback.base,
            fallback.rename_new,
            &mut std::collections::HashSet::new(),
        )?;
        if !fallback.rename_new && crate::output_collision::should_skip(&destination)? {
            return Ok(MixedReceipt::Raster(None));
        }
        let remaining = timeout
            .checked_sub(started.elapsed())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "JPEG fallback timed out"))?;
        estimate.temporary_bytes = 0;
        let reservation = budget.reserve(estimate, cancel, probe)?;
        let converted = pixel_conversion::convert_jpeg_lossless_with_limit(
            &job.source,
            directory,
            &job.journal_dir,
            tools.encoder,
            tools.decoder,
            cancel,
            remaining,
            &job.expected_identity,
            Some(estimate.output_bytes),
        )?;
        if control.is_cancelled() || cancel.load(Ordering::Relaxed) {
            converted.discard()?;
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        if converted.output_bytes() > job.expected_identity.size {
            converted.discard()?;
            return Ok(MixedReceipt::JpegFallback(None));
        }
        if let Err(error) = fallback.checkpoint.revise_active_jpeg_fallback(
            fallback.id,
            &job.destination,
            &destination,
        ) {
            checkpoint_failed.store(true, Ordering::Release);
            return Err(error);
        }
        let mut update = |old: &Path, new: &Path| match fallback.checkpoint.revise_active_output(
            fallback.id,
            old,
            new,
        ) {
            Ok(()) => Ok(()),
            Err(error) => {
                checkpoint_failed.store(true, Ordering::Release);
                Err(error)
            }
        };
        let retry = if fallback.rename_new {
            Some(RenameRetry {
                base: fallback.base,
                checkpoint_update: &mut update,
            })
        } else {
            None
        };
        drop(reservation);
        drop((source_pin, source));
        let converted = converted.for_publication(cancel).await?;
        let receipt = output_commit::commit_jpeg_fallback(
            converted,
            &job.source,
            &destination,
            cancel,
            retry,
            timestamps,
        )?;
        Ok(MixedReceipt::JpegFallback(Some(receipt)))
    }
    .await;
    if result
        .as_ref()
        .err()
        .is_some_and(output_commit::is_publication_uncertain)
    {
        return output_commit::uncertain_outcome(&name, result.err().unwrap());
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
        Ok(MixedReceipt::Raster(Some(receipt))) => {
            let destination = receipt.destination.clone();
            Outcome::Success {
                value: MixedReceipt::Raster(Some(receipt)),
                record: json!({"name":name,"status":"success","outputPath":destination,"encoding":"pixel-lossless","distance":0,"effort":effort,"message":"Converted using lossless pixels."}),
            }
        }
        Ok(MixedReceipt::JpegFallback(Some(receipt))) => {
            let destination = receipt.destination.clone();
            Outcome::Success {
                value: MixedReceipt::JpegFallback(Some(receipt)),
                record: json!({"name":name,"status":"success","outputPath":destination,"encoding":"jpeg-transcode","effort":7,"requestedDistance":0,"requestedEffort":effort,"fallback":true,"message":if pixel_unavailable { "Pixel-lossless verification is unavailable for this JPEG. Verified byte-exact JPEG reconstruction using lossless fallback. Original kept." } else { "Pixel-lossless output was larger than the original. Verified byte-exact JPEG reconstruction using lossless fallback. Original kept." },"originalAction":"kept"}),
            }
        }
        Ok(MixedReceipt::JpegFallback(None)) => Outcome::Skipped {
            value: MixedReceipt::JpegFallback(None),
            record: json!({"name":name,"status":"skipped","message":if pixel_unavailable { "Pixel-lossless verification is unavailable and the transcoded JPEG XL was larger than the original; original kept." } else { "Pixel-lossless and transcoded JPEG XL outputs were both larger than the original; original kept." }}),
        },
        Ok(MixedReceipt::Raster(None)) => Outcome::Skipped {
            value: MixedReceipt::Raster(None),
            record: json!({"name":name,"status":"skipped","message":"Lossless JPEG fallback output already exists; original kept."}),
        },
        Ok(_) => Outcome::Fatal(io::Error::other("Unexpected JPEG conversion receipt")),
        Err(error)
            if error.kind() == io::ErrorKind::Interrupted
                || control.is_cancelled()
                || cancel.load(Ordering::Relaxed) =>
        {
            Outcome::Cancelled
        }
        Err(error) => Outcome::Failure {
            record: json!({"name":name,"status":"error","message":error.to_string()}),
            error,
        },
    }
}
