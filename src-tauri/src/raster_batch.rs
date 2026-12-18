//! Private single-file verified BMP/JFIF lossless pixel executor.
use crate::{
    batch_scheduler::BatchControl,
    checkpointed_batch::Outcome,
    output_commit::CommitReceipt,
    pixel_conversion::{self, Tools},
    resource_estimate::{self, ImageDimensions, ResourceBudget},
    resource_monitor::{self, ResourceReserves},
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

// Only read the fixed header to size a reservation; the independent BMP
// verifier later validates the complete file under that reservation.
fn bmp_dimensions(path: &std::path::Path) -> io::Result<ImageDimensions> {
    let mut header = [0u8; 26];
    std::fs::File::open(path)?.read_exact(&mut header)?;
    if &header[..2] != b"BM" || u32::from_le_bytes(header[14..18].try_into().unwrap()) != 40 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Unsupported BMP header",
        ));
    }
    let width = i32::from_le_bytes(header[18..22].try_into().unwrap());
    let height = i32::from_le_bytes(header[22..26].try_into().unwrap());
    if width <= 0 || height == 0 || height == i32::MIN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid BMP dimensions",
        ));
    }
    Ok(ImageDimensions {
        width: width as u64,
        height: height.unsigned_abs() as u64,
        frames: 1,
    })
}

#[derive(Clone)]
pub enum RasterKind {
    Bmp { scratch_root: PathBuf },
    Jfif { reference_decoder: PathBuf },
}
#[derive(Clone)]
pub struct RasterJob {
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub expected_identity: SourceIdentity,
    pub journal_dir: PathBuf,
    pub kind: RasterKind,
}

pub async fn execute(
    job: RasterJob,
    control: &BatchControl,
    cancel: &AtomicBool,
    tools: &Tools<'_>,
    timeout: Duration,
    effort: u8,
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
        Ok(false) => {}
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
        let directory = job
            .destination
            .parent()
            .ok_or_else(|| io::Error::other("Output directory missing"))?;
        let probe = |needed, active| {
            if control.is_cancelled() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Batch cancelled",
                ));
            }
            resource_monitor::probe_resources(
                directory,
                &job.journal_dir,
                needed,
                active,
                reserves,
            )?;
            if let RasterKind::Bmp { scratch_root } = &job.kind {
                resource_monitor::probe_resources(
                    directory,
                    scratch_root,
                    needed,
                    active,
                    reserves,
                )?;
            }
            Ok(())
        };
        // Marker inspection may read up to 64 MiB. Reserve the configured
        // per-job baseline before that allocation, then upgrade after dimensions
        // are known; releasing first avoids self-deadlock in the shared budget.
        let inspection_reservation = if matches!(&job.kind, RasterKind::Jfif { .. }) {
            let preliminary = resource_estimate::estimate(
                job.expected_identity.size,
                reserves.job_memory_mib(),
                None,
            )
            .map_err(io::Error::other)?;
            Some(budget.reserve(preliminary, cancel, probe)?)
        } else {
            None
        };
        let dimensions = match &job.kind {
            RasterKind::Bmp { .. } => bmp_dimensions(&job.source)?,
            RasterKind::Jfif { .. } => {
                let image = crate::jpeg_inspection::inspect(&job.source)?;
                ImageDimensions {
                    width: image.width.into(),
                    height: image.height.into(),
                    frames: 1,
                }
            }
        };
        source.assert_unchanged(cancel)?;
        drop(inspection_reservation);
        let mut estimate = resource_estimate::estimate(
            job.expected_identity.size,
            reserves.job_memory_mib(),
            Some(dimensions),
        )
        .map_err(io::Error::other)?;
        estimate.output_bytes = estimate.output_bytes.max(1024 * 1024);
        let _reservation = budget.reserve(estimate, cancel, probe)?;
        let t = || Tools {
            encoder: tools.encoder,
            decoder: tools.decoder,
            inspector: tools.inspector,
        };
        let converted = match &job.kind {
            RasterKind::Bmp { scratch_root } => pixel_conversion::convert_bmp_lossless_with_limit(
                &job.source,
                directory,
                &job.journal_dir,
                scratch_root,
                t(),
                true,
                cancel,
                timeout,
                &job.expected_identity,
                Some(estimate.output_bytes),
            )?,
            RasterKind::Jfif { reference_decoder } => {
                pixel_conversion::convert_jfif_pixels_with_limit(
                    &job.source,
                    directory,
                    &job.journal_dir,
                    t(),
                    reference_decoder,
                    true,
                    cancel,
                    timeout,
                    &job.expected_identity,
                    effort,
                    Some(estimate.output_bytes),
                )?
            }
        };
        if control.is_cancelled() || cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        drop(_reservation);
        drop(source);
        let converted = converted.for_publication(cancel).await?;
        crate::output_commit::commit_png_with_policy(
            converted,
            &job.source,
            &job.destination,
            cancel,
            None,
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
            value: Some(receipt),
            record: json!({"name":name,"status":"success","outputPath":job.destination,"encoding":"pixel-lossless"}),
        },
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
