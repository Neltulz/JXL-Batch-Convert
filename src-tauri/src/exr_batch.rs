//! Narrow private RGB EXR mixed-queue job; uses the queue's monitor and budget.
use crate::{
    batch_scheduler::BatchControl,
    checkpointed_batch::Outcome,
    exr_inspection::LinearColor,
    exr_rgb_executor::{self, Tools},
    output_commit::CommitReceipt,
    pixel_conversion,
    resource_estimate::ResourceBudget,
    resource_monitor::ResourceReserves,
    source_identity::{SourceIdentity, SourceSnapshot},
};
use serde_json::json;
use std::{
    io::{self, Read},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};
#[derive(Clone)]
pub struct ExrJob {
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub expected_identity: SourceIdentity,
    pub journal_dir: PathBuf,
    pub scratch_root: PathBuf,
    pub helper: PathBuf,
    pub magick: PathBuf,
}
pub fn review<R>(job: ExrJob, reason: &str, issue: Option<&str>) -> Outcome<R, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("source");
    let error = io::Error::new(io::ErrorKind::Unsupported, reason.to_owned());
    Outcome::Failure {
        record: match issue {
            Some(issue) => {
                json!({"name":name,"status":"needs-review","message":reason,"reviewIssue":issue})
            }
            None => json!({"name":name,"status":"error","message":reason}),
        },
        error,
    }
}
pub async fn execute(
    job: ExrJob,
    control: &BatchControl,
    cancel: &AtomicBool,
    tools: &pixel_conversion::Tools<'_>,
    timeout: Duration,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    failure: &Mutex<Option<String>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> Outcome<Option<CommitReceipt>, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("source")
        .to_owned();
    match crate::output_collision::should_skip(&job.destination) {
        Ok(true) => {
            return Outcome::Skipped {
                value: None,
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
    }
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
        let _pin = source.pin_read_only(cancel)?;
        let mut header_bytes = Vec::new();
        std::fs::File::open(&job.source)?
            .take(1024 * 1024)
            .read_to_end(&mut header_bytes)?;
        let header =
            crate::exr_inspection::inspect_header(&header_bytes, Some(LinearColor::Srgb), None)
                .map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::Unsupported,
                        "EXR layout, channels or color need review",
                    )
                })?;
        if header.alpha || header.single_channel || header.color != LinearColor::Srgb {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "EXR channels or color need review",
            ));
        }
        drop(header_bytes);
        exr_rgb_executor::convert_inner(
            &job.source,
            &job.destination,
            &job.scratch_root,
            &job.journal_dir,
            Tools {
                helper: &job.helper,
                magick: &job.magick,
                encoder: tools.encoder,
                decoder: tools.decoder,
                inspector: tools.inspector,
            },
            LinearColor::Srgb,
            budget,
            reserves,
            timeout,
            cancel,
            timestamps,
            Some((source, _pin)),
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
        Ok(receipt) => Outcome::Success {
            value: Some(receipt),
            record: json!({"name":name,"status":"success","outputPath":job.destination,"encoding":"pixel-lossless","distance":0,"effort":4,"outputBitDepth":"auto","sourceColor":"linear-sRGB"}),
        },
        Err(error)
            if error.kind() == io::ErrorKind::Interrupted
                || control.is_cancelled()
                || cancel.load(Ordering::Relaxed) =>
        {
            Outcome::Cancelled
        }
        Err(error) if error.kind() == io::ErrorKind::Unsupported => {
            let message = error.to_string();
            let issue = (message == "EXR channels or color need review").then_some("exr-channels");
            review(job, &message, issue)
        }
        Err(error) => Outcome::Failure {
            record: json!({"name":name,"status":"error","message":error.to_string()}),
            error,
        },
    }
}

pub async fn execute_lossy(
    job: ExrJob,
    control: &BatchControl,
    cancel: &AtomicBool,
    tools: &pixel_conversion::Tools<'_>,
    timeout: Duration,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    failure: &Mutex<Option<String>>,
    encoding: exr_rgb_executor::LossyExrEncoding,
    comparison: Option<&mut crate::near_comparison::Comparison<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> Outcome<crate::mixed_batch::MixedReceipt, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("source")
        .to_owned();
    match crate::output_collision::should_skip(&job.destination) {
        Ok(true) => {
            return Outcome::Skipped {
                value: crate::mixed_batch::MixedReceipt::LossyExr(None),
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
    }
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
        let _pin = source.pin_read_only(cancel)?;
        let mut header_bytes = Vec::new();
        std::fs::File::open(&job.source)?
            .take(1024 * 1024)
            .read_to_end(&mut header_bytes)?;
        let header =
            crate::exr_inspection::inspect_header(&header_bytes, Some(LinearColor::Srgb), None)
                .map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::Unsupported,
                        "EXR layout, channels or color need review",
                    )
                })?;
        if header.alpha || header.single_channel || header.color != LinearColor::Srgb {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "EXR channels or color need review",
            ));
        }
        drop(header_bytes);
        exr_rgb_executor::convert_inner_lossy(
            &job.source,
            &job.destination,
            &job.scratch_root,
            &job.journal_dir,
            Tools {
                helper: &job.helper,
                magick: &job.magick,
                encoder: tools.encoder,
                decoder: tools.decoder,
                inspector: tools.inspector,
            },
            LinearColor::Srgb,
            budget,
            reserves,
            timeout,
            cancel,
            encoding,
            timestamps,
            Some((source, _pin)),
            comparison,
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
        Ok(crate::near_comparison::Winner::Lossless(receipt)) => {
            let destination = receipt.destination.clone();
            Outcome::Success {
                value: crate::mixed_batch::MixedReceipt::Exr(Some(receipt)),
                record: json!({"name":name,"status":"success","outputPath":destination,"encoding":"pixel-lossless","distance":0,"effort":4,"outputBitDepth":"auto","sourceColor":"linear-sRGB"}),
            }
        }
        Ok(crate::near_comparison::Winner::Near(receipt)) => Outcome::Success {
            value: crate::mixed_batch::MixedReceipt::LossyExr(Some(receipt)),
            record: json!({"name":name,"status":"success","outputPath":job.destination,"encoding":"lossy-exr","distance":encoding.distance(),"effort":encoding.effort(),"outputBitDepth":32,"sourceColor":"linear-sRGB"}),
        },
        Err(error)
            if error.kind() == io::ErrorKind::Interrupted
                || control.is_cancelled()
                || cancel.load(Ordering::Relaxed) =>
        {
            Outcome::Cancelled
        }
        Err(error) if error.kind() == io::ErrorKind::Unsupported => {
            let message = error.to_string();
            let issue = (message == "EXR channels or color need review").then_some("exr-channels");
            review(job, &message, issue)
        }
        Err(error) => Outcome::Failure {
            record: json!({"name":name,"status":"error","message":error.to_string()}),
            error,
        },
    }
}
