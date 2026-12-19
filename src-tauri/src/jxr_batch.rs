//! Private JXR mixed-batch job; no original-file action authority.
use crate::{
    batch_scheduler::BatchControl,
    checkpointed_batch::Outcome,
    mixed_batch::MixedReceipt,
    pixel_conversion,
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
pub struct JxrJob {
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub expected_identity: crate::source_identity::SourceIdentity,
    pub journal_dir: PathBuf,
    pub scratch_root: PathBuf,
    pub helper: PathBuf,
}
pub fn review(job: JxrJob, reason: &str) -> Outcome<MixedReceipt, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("source");
    Outcome::Failure {
        error: io::Error::new(io::ErrorKind::Unsupported, reason.to_owned()),
        record: json!({"name":name,"status":"needs-review","message":reason}),
    }
}
pub async fn execute(
    job: JxrJob,
    control: &BatchControl,
    cancel: &AtomicBool,
    tools: &pixel_conversion::Tools<'_>,
    timeout: Duration,
    encoding: crate::jxr_sdr_conversion::JxrEncoding,
    assume_srgb: bool,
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
                value: MixedReceipt::Jxr(None),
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
        let needed = JobResources {
            memory_bytes: 1536u64.max(reserves.job_memory_mib()) * 1024 * 1024,
            temporary_bytes: 40 * 1024 * 1024,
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
        let snapshot = crate::source_identity::SourceSnapshot::capture(&job.source, cancel)?;
        if snapshot.identity != job.expected_identity {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Source changed since review",
            ));
        }
        let pin = snapshot.pin_read_only(cancel)?;
        let embedded_icc =
            crate::jxr_icc_protocol::has_profile(&job.source, &job.expected_identity, cancel)?;
        if !embedded_icc && !assume_srgb {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Choose sRGB for this untagged JPEG XR source before conversion",
            ));
        }
        let icc_helper = tools
            .decoder
            .parent()
            .ok_or_else(|| io::Error::other("JPEG XR helper directory unavailable"))?
            .join("jxr-icc.exe");
        let encode = |encoding| if embedded_icc {
            crate::jxr_sdr_conversion::convert_profiled(
                &job.source,
                output,
                &job.scratch_root,
                crate::jxr_sdr_conversion::Tools {
                    helper: &icc_helper,
                    encoder: tools.encoder,
                    decoder: tools.decoder,
                    inspector: tools.inspector,
                },
                encoding,
                cancel,
                timeout.min(Duration::from_secs(120)),
            )
        } else {
            crate::jxr_sdr_conversion::convert(
                &job.source,
                output,
                &job.scratch_root,
                crate::jxr_sdr_conversion::Tools {
                    helper: &job.helper,
                    encoder: tools.encoder,
                    decoder: tools.decoder,
                    inspector: tools.inspector,
                },
                true,
                encoding,
                cancel,
                timeout.min(Duration::from_secs(120)),
            )
        };
        let converted = crate::near_comparison::select(comparison, &mut destination, cancel,
            || encode(encoding), || encode(encoding.pixel_lossless()))?;
        pin.assert_unchanged(cancel)?;
        drop(_reservation);
        drop((pin, snapshot));
        let converted = converted.for_publication(cancel).await?;
        let receipt = crate::output_commit::commit_jxr_sdr_with_times(
            converted,
            &job.source,
            &destination,
            cancel,
            timestamps,
        )?;
        Ok((receipt, embedded_icc))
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
        Ok((receipt, embedded_icc)) => Outcome::Success {
            value: MixedReceipt::Jxr(Some(receipt)),
            record: json!({"name":name,"status":"success","outputPath":destination,"encoding":if encoding.lossless() { "pixel-lossless" } else { "lossy-pixels" },"distance":encoding.distance(),"effort":encoding.effort(),"outputBitDepth":8,"sourceColor":if embedded_icc {"embedded ICC"} else {"sRGB (assumed)"},"message":"Original retained for review"}),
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
