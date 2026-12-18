//! Private narrow IFF job, sharing the mixed batch budget and live monitor.
use crate::{
    batch_scheduler::BatchControl,
    checkpointed_batch::Outcome,
    mixed_batch::{IffReviewJob, MixedReceipt},
    pixel_conversion,
    resource_estimate::ResourceBudget,
    resource_monitor::ResourceReserves,
};
use serde_json::json;
use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

/// Execute only a reviewed, identity-bound straight-alpha RGBA16 choice.
#[cfg(windows)]
pub async fn execute_rgba16(
    job: IffReviewJob,
    alpha: &crate::per_file_settings::IffAlpha,
    color: Option<&crate::per_file_settings::Color>,
    control: &BatchControl,
    cancel: &AtomicBool,
    tools: &pixel_conversion::Tools<'_>,
    timeout: Duration,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    failure: &Mutex<Option<String>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> Outcome<MixedReceipt, io::Error> {
    use crate::{
        iff_inspection::IffColor,
        per_file_settings::{Color, IffAlpha},
        resource_estimate::JobResources,
    };
    let color = match (alpha, color) {
        (IffAlpha::Straight, Some(Color::Srgb)) => IffColor::Srgb,
        (IffAlpha::Straight, Some(Color::LinearSrgb)) => IffColor::LinearSrgb,
        (IffAlpha::Straight, Some(Color::Acescg)) => IffColor::AcesCg,
        _ => {
            return review(
                job,
                "Choose a supported color and straight alpha interpretation for this IFF",
                Some("iff-unknown-color"),
            )
        }
    };
    let name = job
        .source
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("source")
        .to_owned();
    let result = async {
        if control.is_cancelled() || cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        let directory = job
            .destination
            .parent()
            .ok_or_else(|| io::Error::other("Output directory missing"))?;
        let estimate = JobResources {
            memory_bytes: 768u64.max(reserves.job_memory_mib()) * 1024 * 1024,
            temporary_bytes: 80 * 1024 * 1024,
            output_bytes: 64 * 1024 * 1024,
        };
        let _reservation = budget.reserve(estimate, cancel, |needed, active| {
            crate::resource_monitor::probe_resources(
                directory,
                &job.journal_dir,
                needed,
                active,
                reserves,
            )?;
            crate::resource_monitor::probe_resources(
                &job.scratch_root,
                &job.journal_dir,
                needed,
                active,
                reserves,
            )
        })?;
        let source = crate::source_identity::SourceSnapshot::capture(&job.source, cancel)?;
        if source.identity != job.expected_identity {
            return Err(io::Error::other("Source changed since review"));
        }
        let _pin = source.pin_read_only(cancel)?;
        let verified = crate::iff_rgba16_conversion::convert_for_destination(
            &job.source,
            directory,
            &job.scratch_root,
            crate::iff_rgba16_conversion::Tools {
                encoder: tools.encoder,
                decoder: tools.decoder,
                inspector: tools.inspector,
            },
            color,
            crate::iff_safe_preview::AlphaAssociation::Straight,
            cancel,
            timeout.min(Duration::from_secs(600)),
        )?;
        _pin.assert_unchanged(cancel)?;
        drop(_reservation);
        drop((_pin, source));
        let verified = verified.for_publication(cancel).await?;
        crate::output_commit::commit_iff_rgba16_with_times(
            verified,
            &job.source,
            &job.destination,
            cancel,
            timestamps,
        )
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
    match result {
        Ok(receipt) => Outcome::Success {
            value: MixedReceipt::IffRgba16(Some(receipt)),
            record: json!({"name":name,"status":"success","outputPath":job.destination,"encoding":"pixel-lossless","distance":0,"effort":4,"outputBitDepth":16,"sourceColor":format!("{color:?}"),"message":"Original retained for review"}),
        },
        Err(error)
            if error.kind() == io::ErrorKind::Interrupted
                || control.is_cancelled()
                || cancel.load(Ordering::Relaxed) =>
        {
            Outcome::Cancelled
        }
        Err(error) if error.kind() == io::ErrorKind::Unsupported => {
            review(job, &error.to_string(), Some("iff-unsupported-layout"))
        }
        Err(error) => Outcome::Failure {
            record: json!({"name":name,"status":"error","message":error.to_string()}),
            error,
        },
    }
}
pub fn review(
    job: IffReviewJob,
    reason: &str,
    issue: Option<&str>,
) -> Outcome<MixedReceipt, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("source");
    Outcome::Failure {
        error: io::Error::new(io::ErrorKind::Unsupported, reason.to_owned()),
        record: match issue {
            Some(issue) => {
                json!({"name":name,"status":"needs-review","message":reason,"reviewIssue":issue})
            }
            None => json!({"name":name,"status":"error","message":reason}),
        },
    }
}
#[cfg(windows)]
pub async fn execute(
    job: IffReviewJob,
    control: &BatchControl,
    cancel: &AtomicBool,
    tools: &pixel_conversion::Tools<'_>,
    encoding: &pixel_conversion::PngEncoding,
    timeout: Duration,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    failure: &Mutex<Option<String>>,
    mut comparison: Option<&mut crate::near_comparison::Comparison<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> Outcome<MixedReceipt, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("source")
        .to_owned();
    match crate::output_collision::should_skip(&job.destination) {
        Ok(true) => {
            return Outcome::Skipped {
                value: MixedReceipt::Iff(None),
                record: json!({"name":name,"status":"skipped","outputPath":job.destination,"message":"Output already exists"}),
            }
        }
        Err(error) => {
            return Outcome::Failure {
                record: json!({"name":name,"status":"error","message":error.to_string()}),
                error,
            }
        }
        Ok(false) => (),
    };
    let result = async {
        if control.is_cancelled() || cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        let source = crate::source_identity::SourceSnapshot::capture(&job.source, cancel)?;
        if source.identity != job.expected_identity {
            return Err(io::Error::other("Source changed since batch acceptance"));
        }
        let _pin = source.pin_read_only(cancel)?;
        crate::iff_rgb_executor::convert_inner(
            &job.source,
            &job.destination,
            &job.scratch_root,
            &job.journal_dir,
            crate::iff_rgb_executor::Tools {
                encoder: tools.encoder,
                decoder: tools.decoder,
                inspector: tools.inspector,
            },
            crate::iff_inspection::IffColor::Srgb,
            budget,
            reserves,
            timeout,
            cancel,
            timestamps,
            Some((source, _pin)),
            Some(encoding),
            comparison.as_deref_mut(),
        ).await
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
    match result {
        Ok(receipt) => { let destination = receipt.destination.clone(); Outcome::Success {
            value: MixedReceipt::Iff(Some(receipt)),
            record: json!({"name":name,"status":"success","outputPath":destination,"encoding":if encoding.encoder().distance == 0.0 || comparison.as_ref().is_some_and(|v| v.won()) {"pixel-lossless"} else {"lossy-pixels"},"distance":if comparison.as_ref().is_some_and(|v| v.won()) { 0.0 } else { encoding.encoder().distance },"effort":encoding.encoder().effort,"outputBitDepth":"auto","sourceColor":"sRGB","message":"Original retained for review"}),
        } },
        Err(error)
            if error.kind() == io::ErrorKind::Interrupted
                || control.is_cancelled()
                || cancel.load(Ordering::Relaxed) =>
        {
            Outcome::Cancelled
        }
        Err(error) if error.kind() == io::ErrorKind::Unsupported => {
            review(job, &error.to_string(), None)
        }
        Err(error) => Outcome::Failure {
            record: json!({"name":name,"status":"error","message":error.to_string()}),
            error,
        },
    }
}
#[cfg(not(windows))]
pub async fn execute(
    job: IffReviewJob,
    _: &BatchControl,
    _: &AtomicBool,
    _: &pixel_conversion::Tools<'_>,
    _: &pixel_conversion::PngEncoding,
    _: Duration,
    _: &ResourceBudget,
    _: ResourceReserves,
    _: &Mutex<Option<String>>,
    _: Option<&mut crate::near_comparison::Comparison<'_>>,
    _: Option<crate::output_times::TimestampPolicy<'_>>,
) -> Outcome<MixedReceipt, io::Error> {
    review(job, "IFF conversion requires Windows", None)
}
