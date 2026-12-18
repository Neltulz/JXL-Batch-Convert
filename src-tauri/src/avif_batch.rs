//! Private bounded AVIF mixed job. Unsupported layouts fail per file and keep
//! the original. Scratch growth is estimated, not an OS-enforced file quota.
use crate::{
    batch_scheduler::BatchControl, checkpointed_batch::Outcome, output_commit::AvifReceipt,
    pixel_conversion::Tools, resource_estimate::ResourceBudget, resource_monitor::ResourceReserves,
    source_identity::SourceIdentity,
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
pub struct AvifJob {
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub expected_identity: SourceIdentity,
    pub journal_dir: PathBuf,
    pub scratch_root: PathBuf,
    pub decoder: PathBuf,
    pub planned_source_depth: Option<u8>,
}
pub async fn execute(
    job: AvifJob,
    control: &BatchControl,
    cancel: &AtomicBool,
    tools: &Tools<'_>,
    timeout: Duration,
    encoding: crate::avif_executor::AvifEncoding,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    failure: &Mutex<Option<String>>,
    comparison: Option<&mut crate::near_comparison::Comparison<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> Outcome<Option<AvifReceipt>, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|s| s.to_str())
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
        Ok(false) => {}
    }
    let result = crate::avif_executor::convert(
        &job.source,
        &job.destination,
        &job.scratch_root,
        &job.journal_dir,
        &job.decoder,
        tools,
        &job.expected_identity,
        encoding,
        job.planned_source_depth,
        budget,
        reserves,
        timeout,
        cancel,
        comparison,
        timestamps,
    ).await;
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
        Ok(receipt) => {
            let destination = receipt.destination.clone();
            Outcome::Success {
                value: Some(receipt),
                record: json!({"name":name,"status":"success","outputPath":destination,"encoding":if encoding.is_lossy() {"lossy-avif"} else {"pixel-lossless"},"distance":encoding.distance(),"effort":encoding.effort(),"outputBitDepth":16,"sourceColor":"sRGB","message":"Original retained for review"}),
            }
        }
        Err(error)
            if error.kind() == io::ErrorKind::Interrupted
                || control.is_cancelled()
                || cancel.load(Ordering::Relaxed) =>
        {
            Outcome::Cancelled
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::InvalidData
            ) =>
        {
            let reason = if error.to_string()
                == "AVIF source precision does not match its output plan; original kept."
            {
                "AVIF source precision does not match its output plan; original kept."
            } else {
                "This AVIF layout, color, alpha or precision is not supported; the original was kept."
            };
            Outcome::Failure {
                record: json!({"name":name,"status":"error","message":reason}),
                error: io::Error::new(io::ErrorKind::Unsupported, reason),
            }
        }
        Err(error) => Outcome::Failure {
            record: json!({"name":name,"status":"error","message":error.to_string()}),
            error,
        },
    }
}
