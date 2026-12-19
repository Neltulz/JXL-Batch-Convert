//! Single composite or static raster job with publication evidence for protected moves.
use crate::{
    batch_scheduler::BatchControl,
    checkpointed_batch::Outcome,
    mixed_batch::MixedReceipt,
    pixel_conversion::{self, Tools},
    resource_estimate::ResourceBudget,
    resource_monitor::ResourceReserves,
};
use serde_json::json;
use std::{
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

#[derive(Clone)]
pub struct StillJob {
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub expected_identity: crate::source_identity::SourceIdentity,
    pub journal_dir: PathBuf,
    pub scratch_root: PathBuf,
}

pub struct StillReceipt {
    pub(crate) commit: crate::output_commit::CommitReceipt,
    pub destination: PathBuf,
    pub source_bytes: u64,
    pub output_bytes: u64,
}

fn review(job: StillJob, message: &str) -> Outcome<MixedReceipt, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("source");
    Outcome::Failure {
        error: io::Error::new(io::ErrorKind::Unsupported, message),
        // No still raster review workflow exists yet; recording an unsupported review
        // issue would make the durable checkpoint impossible to restore.
        record: json!({"name":name,"status":"error","message":message}),
    }
}
pub async fn execute(
    job: StillJob,
    control: &BatchControl,
    cancel: &AtomicBool,
    tools: &Tools<'_>,
    encoding: &pixel_conversion::PngEncoding,
    timeout: Duration,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    failure: &Mutex<Option<String>>,
    comparison: Option<&mut crate::near_comparison::Comparison<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> Outcome<MixedReceipt, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("source")
        .to_owned();
    match crate::output_collision::should_skip(&job.destination) {
        Ok(true) => {
            return Outcome::Skipped {
                value: MixedReceipt::Still(None),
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
    let mut destination = job.destination.clone();
    let comparing = comparison.is_some();
    let result = async {
        if control.is_cancelled() || cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        let output = job
            .destination
            .parent()
            .ok_or_else(|| io::Error::other("Output directory missing"))?;
        let encode = |encoding: &pixel_conversion::PngEncoding| pixel_conversion::still::convert(
            &job,
            tools,
            encoding,
            cancel,
            timeout,
            |mut needed| {
                needed.output_bytes = crate::near_comparison::output_budget(needed.output_bytes, comparing);
                needed.memory_bytes = needed
                    .memory_bytes
                    .max(reserves.job_memory_mib() * 1024 * 1024);
                budget.reserve(needed, cancel, |required, active| {
                    crate::resource_monitor::probe_resources(
                        output,
                        &job.journal_dir,
                        required,
                        active,
                        reserves,
                    )?;
                    crate::resource_monitor::probe_resources(
                        &job.scratch_root,
                        &job.journal_dir,
                        required,
                        active,
                        reserves,
                    )
                })
            },
        );
        let converted = crate::near_comparison::select(comparison, &mut destination, cancel,
            || encode(encoding), || encode(&crate::near_comparison::lossless(encoding)?))?;

        if control.is_cancelled() || cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        let converted = converted.for_publication(cancel).await?;
        let receipt = crate::output_commit::commit_png_with_policy(
            converted,
            &job.source,
            &destination,
            cancel,
            None,
            timestamps,
        )?;
        // Retain publication evidence for a configured protected move.
        Ok(StillReceipt {
            source_bytes: receipt.source_identity().size,
            output_bytes: receipt.output_identity().size,
            destination: receipt.destination.clone(),
            commit: receipt,
        })
    }
    .await;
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
            value: MixedReceipt::Still(Some(receipt)),
            record: json!({"name":name,"status":"success","outputPath":destination,"encoding":if encoding.encoder().distance == 0.0 {"pixel-lossless"} else {"lossy-pixels"},"distance":encoding.encoder().distance,"effort":encoding.encoder().effort,"sourceColor":"sRGB (assumed)","message":"Converted rendered pixels only. Original retained."}),
        },
        Err(error)
            if error.kind() == io::ErrorKind::Interrupted
                || control.is_cancelled()
                || cancel.load(Ordering::Acquire) =>
        {
            Outcome::Cancelled
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::InvalidData
            ) =>
        {
            review(job, &error.to_string())
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => review(
            job,
            "Output appeared during conversion; review before retrying",
        ),
        Err(error) => Outcome::Failure {
            record: json!({"name":name,"status":"error","message":error.to_string()}),
            error,
        },
    }
}
