//! Private sRGB GIF job. Original actions are never authorized.
use crate::{
    batch_scheduler::BatchControl,
    checkpointed_batch::Outcome,
    mixed_batch::MixedReceipt,
    pixel_conversion::{self, Tools},
    resource_estimate::{JobResources, ResourceBudget},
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
pub struct GifJob {
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub expected_identity: crate::source_identity::SourceIdentity,
    pub journal_dir: PathBuf,
    pub scratch_root: PathBuf,
}

pub fn review(job: GifJob, message: &str) -> Outcome<MixedReceipt, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("source");
    Outcome::Failure {
        error: io::Error::new(io::ErrorKind::Unsupported, message),
        // No GIF review workflow exists yet; recording an unsupported review
        // issue would make the durable checkpoint impossible to restore.
        record: json!({"name":name,"status":"error","message":message}),
    }
}
pub async fn execute(
    job: GifJob,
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
                value: MixedReceipt::Gif(None),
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
    let mut animated = false;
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
        let needed = JobResources {
            memory_bytes: 1024u64.max(reserves.job_memory_mib()) * 1024 * 1024,
            temporary_bytes: 160 * 1024 * 1024,
            output_bytes: crate::near_comparison::output_budget(40 * 1024 * 1024, comparing),
        };
        let needed = crate::near_comparison::pair_resources(needed, comparison.as_deref());
        let _reservation = budget.reserve(needed, cancel, |required, active| {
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
        })?;
        let encode = |encoding: &pixel_conversion::PngEncoding| pixel_conversion::convert_gif(
            &job.source,
            output,
            &job.journal_dir,
            &job.scratch_root,
            Tools {
                encoder: tools.encoder,
                decoder: tools.decoder,
                inspector: tools.inspector,
            },
            true,
            cancel,
            timeout,
            &job.expected_identity,
            Some(40 * 1024 * 1024),
            encoding,
        );
        let converted = crate::near_comparison::select(comparison, &mut destination, cancel,
            || encode(encoding), || encode(&crate::near_comparison::lossless(encoding)?))?;
        animated = converted.animated;

        drop(_reservation);
        let converted = converted.for_publication(cancel).await?;
        crate::output_commit::commit_gif(
            converted,
            &job.source,
            &destination,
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
            value: MixedReceipt::Gif(Some(receipt)),
            record: json!({"name":name,"status":"success","outputPath":destination,"encoding":if encoding.encoder().distance == 0.0 {"pixel-lossless"} else {"lossy-pixels"},"distance":encoding.encoder().distance,"effort":encoding.encoder().effort,"sourceColor":"sRGB (assumed)","message":if animated { "Animated GIF converted; original retained." } else { "Original retained for review" }}),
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
            review(job, "GIF layout, timing, transparency or metadata needs review")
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
