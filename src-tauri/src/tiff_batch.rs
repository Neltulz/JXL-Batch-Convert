//! Private TIFF job for verified RGB samples and color.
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
pub struct TiffJob {
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub expected_identity: crate::source_identity::SourceIdentity,
    pub journal_dir: PathBuf,
    pub scratch_root: PathBuf,
    pub helper: PathBuf,
}

pub fn review(job: TiffJob, message: &str) -> Outcome<MixedReceipt, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("source");
    Outcome::Failure {
        error: io::Error::new(io::ErrorKind::Unsupported, message),
        // No TIFF review workflow exists yet; recording an unsupported review
        // issue would make the durable checkpoint impossible to restore.
        record: json!({"name":name,"status":"error","message":message}),
    }
}
pub async fn execute(
    job: TiffJob,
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
                value: MixedReceipt::Tiff(None),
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
    // An ICC-to-sRGB conversion changes source samples. Never advertise a
    // lossless comparison result for that case; keep the source protected.
    let comparison = if crate::tiff_reference::needs_color_normalization(&job.source).unwrap_or(true) {
        None
    } else {
        comparison
    };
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
            memory_bytes: 2048u64.max(reserves.job_memory_mib()) * 1024 * 1024,
            temporary_bytes: 320 * 1024 * 1024,
            output_bytes: crate::near_comparison::output_budget(160 * 1024 * 1024, comparing),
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
        let encode = |encoding: &pixel_conversion::PngEncoding| crate::tiff_conversion::convert(
            &job.source,
            &job.destination,
            &job.scratch_root,
            &job.journal_dir,
            &job.helper,
            tools,
            &job.expected_identity,
            encoding,
            encoding.assumes_untagged_srgb(),
            timeout,
            cancel,
        );
        let converted = crate::near_comparison::select(comparison, &mut destination, cancel,
            || encode(encoding), || encode(&crate::near_comparison::lossless(encoding)?))?;

        let has_icc = converted.has_icc;
        let has_ancillary = converted.has_ancillary;
        let color_normalized = converted.color_normalized;
        drop(_reservation);
        let converted = converted.for_publication(cancel).await?;
        let receipt = crate::output_commit::commit_tiff(
            converted,
            &job.source,
            &destination,
            cancel,
            timestamps,
        )?;
        Ok((receipt, has_icc, has_ancillary, color_normalized))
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
        Ok((receipt, has_icc, has_ancillary, color_normalized)) => {
            let depth = receipt.depth;
            let source_color = if has_icc {
                "Embedded ICC"
            } else {
                "sRGB (assumed)"
            };
            let message = if color_normalized {
                "TIFF color profile was converted to sRGB; original metadata remains protected"
            } else if has_ancillary {
                "TIFF descriptive metadata remains in the retained original"
            } else {
                "Original retained for review"
            };
            Outcome::Success {
                value: MixedReceipt::Tiff(Some(receipt)),
                record: json!({"name":name,"status":"success","outputPath":destination,"encoding":if color_normalized {"color-normalized"} else if encoding.encoder().distance == 0.0 {"pixel-lossless"} else {"lossy-pixels"},"distance":encoding.encoder().distance,"effort":encoding.encoder().effort,"sourceColor":source_color,"outputBitDepth":depth,"message":message}),
            }
        }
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
