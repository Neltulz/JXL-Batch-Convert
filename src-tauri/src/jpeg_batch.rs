//! Private, lossless JPEG-transcode batch foundation. Not an IPC endpoint.
//! Caller provides previously authorized sources, trusted tools, and app-owned
//! journal and reconstruction directories. Originals are never changed.
use crate::{
    batch_scheduler::{BatchControl, BatchEvent, BatchResults},
    checkpoint::QueueCheckpoint,
    checkpointed_batch::{self, BatchError, Completed, Outcome},
    output_commit::{commit_png_with_policy, CommitReceipt, RenameRetry},
    pixel_conversion::convert_jpeg_lossless_with_limit,
    resource_monitor::{self, ResourceReserves},
    source_identity::SourceIdentity,
};
use serde_json::json;
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

#[derive(Clone)]
pub struct JpegJob {
    pub id: String,
    pub source: PathBuf,
    pub expected_identity: SourceIdentity,
    pub destination: PathBuf,
    pub journal_dir: PathBuf,
    pub reconstruction_root: PathBuf,
}
pub struct JpegTools<'a> {
    pub encoder: &'a Path,
    pub decoder: &'a Path,
}
pub struct JpegReceipt {
    commit: CommitReceipt,
}
impl JpegReceipt {
    #[cfg(test)]
    pub(crate) fn fixture(commit: CommitReceipt) -> Self {
        Self { commit }
    }
    pub(crate) fn commit(&self) -> &CommitReceipt {
        &self.commit
    }
    pub(crate) fn into_commit(self) -> CommitReceipt {
        self.commit
    }
}
pub struct JpegBatchReport {
    pub results: BatchResults<Completed<JpegReceipt>, BatchError<io::Error>>,
    pub resource_error: Option<String>,
}

/// Bounded workers use lossless JPEG reconstruction only. Encoder options are
/// intentionally fixed; quality/bit-depth/pixel re-encode settings are unsupported.
/// A successful result follows exact SHA-256 reconstruction verification and a
/// no-clobber journaled commit. Reconstruction files are retained for review.
pub fn run<G: FnMut(BatchEvent)>(
    jobs: Vec<JpegJob>,
    workers: usize,
    control: &BatchControl,
    checkpoint: &QueueCheckpoint,
    tools: &JpegTools<'_>,
    cancel: &AtomicBool,
    timeout: Duration,
    reserves: ResourceReserves,
    event: G,
) -> Result<JpegBatchReport, &'static str> {
    run_with_probe(
        jobs,
        workers,
        control,
        checkpoint,
        tools,
        cancel,
        timeout,
        reserves,
        event,
        resource_monitor::live_probe,
    )
}

fn run_with_probe<
    G: FnMut(BatchEvent),
    P: Fn(&[PathBuf], ResourceReserves) -> io::Result<()> + Sync,
>(
    jobs: Vec<JpegJob>,
    workers: usize,
    control: &BatchControl,
    checkpoint: &QueueCheckpoint,
    tools: &JpegTools<'_>,
    cancel: &AtomicBool,
    timeout: Duration,
    reserves: ResourceReserves,
    event: G,
    probe: P,
) -> Result<JpegBatchReport, &'static str> {
    let paths: std::collections::HashSet<_> = jobs
        .iter()
        .flat_map(|job| {
            [
                job.destination
                    .parent()
                    .unwrap_or(&job.destination)
                    .to_owned(),
                job.journal_dir.clone(),
                job.reconstruction_root.clone(),
            ]
        })
        .collect();
    let paths: Vec<_> = paths.into_iter().collect();
    let finished = AtomicBool::new(false);
    let child_cancel = AtomicBool::new(false);
    let failure = Mutex::new(None);
    let results = std::thread::scope(|scope| {
        scope.spawn(|| {
            resource_monitor::monitor(&finished, &child_cancel, cancel, control, &failure, || {
                probe(&paths, reserves)
            })
        });
        let _stop = resource_monitor::StopMonitor(&finished);
        let budget = crate::resource_estimate::ResourceBudget::default();
        let items = jobs.into_iter().map(|job| (job.id.clone(), job)).collect();
        checkpointed_batch::run(
            items,
            workers,
            control,
            checkpoint,
            |job, control| {
                crate::publication_phase::single(execute_job(
                    job,
                    control,
                    &child_cancel,
                    tools,
                    timeout,
                    &budget,
                    reserves,
                    &failure,
                    None,
                    None,
                ))
            },
            event,
        )
    })?;
    let resource_error = failure
        .into_inner()
        .map_err(|_| "Resource monitor state unavailable")?;
    Ok(JpegBatchReport {
        results,
        resource_error,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{
        batch_scheduler::JobResult,
        checkpoint::{Checkpoint, QueueState},
        output_commit::review_intent,
        process_runner::run_tool,
        source_identity::SourceSnapshot,
    };
    use std::{collections::BTreeMap, fs};
    #[test]
    fn probe_failure_before_start_reports_reason_and_preserves_original() {
        let root = std::env::temp_dir().join(format!("jxl-jpeg-probe-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("original.jpg");
        fs::write(&source, b"untouched fixture").unwrap();
        let cancel = AtomicBool::new(false);
        let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let id = uuid::Uuid::new_v4().to_string();
        let checkpoint = QueueCheckpoint::new(root.join("checkpoint.json"));
        checkpoint
            .begin(Checkpoint {
                version: 1,
                settings: json!({}),
                files: vec![json!({"id":id,"path":source})],
                states: [(id.clone(), QueueState::Pending)].into(),
                modified: BTreeMap::new(),
                results: BTreeMap::new(),
                identities: BTreeMap::new(),
            })
            .unwrap();
        let job = JpegJob {
            id: id.clone(),
            source: source.clone(),
            expected_identity: identity,
            destination: root.join("out.jxl"),
            journal_dir: root.join("journal"),
            reconstruction_root: root.clone(),
        };
        let control = BatchControl::new();
        control.set_paused(true);
        let tool = root.join("unused.exe");
        let report = run_with_probe(
            vec![job],
            1,
            &control,
            &checkpoint,
            &JpegTools {
                encoder: &tool,
                decoder: &tool,
            },
            &cancel,
            Duration::from_secs(10),
            ResourceReserves::new(444, 888).unwrap(),
            |_| {},
            |_, limits| {
                assert_eq!(limits.disk_mib(), 444);
                assert_eq!(limits.memory_mib(), 888);
                Err(io::Error::other("simulated disk probe failure"))
            },
        )
        .unwrap();
        assert!(report.results.cancelled);
        assert!(report.results.items[0].is_none());
        assert!(report
            .resource_error
            .unwrap()
            .contains("simulated disk probe failure"));
        assert_eq!(
            checkpoint.read().unwrap().unwrap().states[&id],
            QueueState::Pending
        );
        assert_eq!(fs::read(&source).unwrap(), b"untouched fixture");
        assert!(!root.join("out.jxl").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_jpeg_transcode_reconstructs_and_commits_without_touching_original() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (magick, encoder, decoder) = (
            bin.join("imagemagick/magick.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
        );
        if !magick.is_file() || !encoder.is_file() || !decoder.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-jpeg-batch-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.jpg");
        let cancel = AtomicBool::new(false);
        run_tool(
            &magick,
            &[
                "-size".into(),
                "4x4".into(),
                "xc:red".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let id = uuid::Uuid::new_v4().to_string();
        let checkpoint = QueueCheckpoint::new(root.join("checkpoint.json"));
        checkpoint
            .begin(Checkpoint {
                version: 1,
                settings: json!({}),
                files: vec![json!({"id":id,"path":source})],
                states: [(id.clone(), QueueState::Pending)].into(),
                modified: BTreeMap::new(),
                results: BTreeMap::new(),
                identities: BTreeMap::new(),
            })
            .unwrap();
        let job = JpegJob {
            id: id.clone(),
            source: source.clone(),
            expected_identity: identity,
            destination: root.join("source.jxl"),
            journal_dir: root.join("journal"),
            reconstruction_root: root.clone(),
        };
        let result = run(
            vec![job],
            1,
            &BatchControl::new(),
            &checkpoint,
            &JpegTools {
                encoder: &encoder,
                decoder: &decoder,
            },
            &cancel,
            Duration::from_secs(30),
            ResourceReserves::default(),
            |_| {},
        )
        .unwrap();
        let receipt = match result.results.items.into_iter().next().unwrap().unwrap() {
            JobResult::Success(Completed::Success(value)) => value,
            _ => panic!("JPEG conversion failed"),
        };
        assert!(
            review_intent(&receipt.commit.intent_path)
                .unwrap()
                .completion_marker_present
        );
        assert!(!fs::read_dir(&root).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("jxl-jpeg-")));
        assert_eq!(fs::read(&source).unwrap(), original);
        assert!(root.join("source.jxl").is_file());
        let receipt = crate::original_protection_evidence::AutomaticReceipt::from(receipt);
        let destination = root.join("moved.jpg");
        assert!(
            crate::original_eligibility::assess_automatic_verified(
                &receipt,
                &destination,
                false,
                false,
                &cancel
            )
            .unwrap()
            .is_none()
        );
        let auto = crate::original_eligibility::assess_automatic_verified(
            &receipt,
            &destination,
            true,
            false,
            &cancel,
        )
        .unwrap()
        .unwrap();
        assert_eq!(auto.approved_destination(), Some(destination.as_path()));
        assert!(auto.protection_reasons().is_empty());
        drop(auto);
        let kept = crate::original_eligibility::assess_automatic_verified(
            &receipt,
            &destination,
            true,
            true,
            &cancel,
        )
        .unwrap();
        assert_eq!(
            kept.is_none(),
            receipt.commit().output_identity().size >= receipt.commit().source_identity().size
        );
        drop(kept);
        let saved = checkpoint.read().unwrap().unwrap();
        assert_eq!(saved.states[&id], QueueState::Succeeded);
        assert_eq!(saved.results[&id]["encoding"], "lossless-jpeg-transcode");
        let second_id = uuid::Uuid::new_v4().to_string();
        let second = QueueCheckpoint::new(root.join("second.json"));
        second
            .begin(Checkpoint {
                version: 1,
                settings: json!({}),
                files: vec![json!({"id":second_id,"path":source})],
                states: [(second_id.clone(), QueueState::Pending)].into(),
                modified: BTreeMap::new(),
                results: BTreeMap::new(),
                identities: BTreeMap::new(),
            })
            .unwrap();
        let mut changed = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        changed.sha256 = "0".repeat(64);
        let wrong = JpegJob {
            id: second_id.clone(),
            source: source.clone(),
            expected_identity: changed,
            destination: root.join("other.jxl"),
            journal_dir: root.join("journal"),
            reconstruction_root: root.clone(),
        };
        let rejected = run(
            vec![wrong],
            1,
            &BatchControl::new(),
            &second,
            &JpegTools {
                encoder: &encoder,
                decoder: &decoder,
            },
            &cancel,
            Duration::from_secs(30),
            ResourceReserves::default(),
            |_| {},
        )
        .unwrap();
        assert!(matches!(
            rejected.results.items[0],
            Some(JobResult::Failure(_))
        ));
        assert_eq!(
            second.read().unwrap().unwrap().states[&second_id],
            QueueState::Failed
        );
        assert!(!root.join("other.jxl").exists());
        assert_eq!(fs::read(&source).unwrap(), original);
        {
            let catalog = std::sync::Arc::new(crate::drop_intake::DropState::default());
            let intake = crate::drop_intake::build_result(
                crate::catalog::discover(&[source.clone()], &[]),
                &catalog,
            )
            .unwrap();
            let json = serde_json::to_value(intake).unwrap();
            let file_id = json["files"][0]["id"].as_str().unwrap().to_owned();
            let paths = crate::batch_adapter::TrustedBatchPaths {
                checkpoint: root.join("coordinator.json"),
                journal: root.join("journal"),
                scratch_root: root.clone(),
                reference_decoder: magick.clone(),
                encoder: encoder.clone(),
                decoder: decoder.clone(),
                inspector: root.join("jxlinfo.exe"),
            };
            let adapter = crate::batch_adapter::BatchAdapter::new(catalog.clone(), paths);
            let (coordinator, _, journal) = adapter.move_dependencies();
            let batch_id = coordinator.start_empty_for_test().unwrap();
            let runtime = crate::original_move_coordinator::MoveRuntime::from_batch_adapter(
                &adapter,
                crate::thumbnail_commands::ThumbnailState::default(),
            );
            let (tx, _rx) = std::sync::mpsc::channel();
            let final_destination = root.join("_JXLBC_Originals").join("moved.jpg");
            let deferred = crate::original_auto_move::DeferredOriginalAction {
                delete: false,
                file_id,
                receipt,
                destination: final_destination.clone(),
                enabled: true,
                keep_if_not_smaller: false,
            };
            let outcomes = crate::original_auto_move::supervise_after_drain(
                &coordinator,
                batch_id,
                &runtime,
                &journal,
                vec![deferred],
                &cancel,
                &tx,
            )
            .unwrap();
            assert!(matches!(
                outcomes.as_slice(),
                [crate::original_auto_move::Outcome::Moved]
            ));
            assert!(!source.exists());
            assert_eq!(fs::read(&final_destination).unwrap(), original);
            assert!(root.join("source.jxl").exists());
            let review = crate::original_auto_move::review_deferred(&journal).unwrap();
            assert_eq!(review.len(), 1);
            assert_eq!(review[0].1, "moved-needs-review");
        }
        fs::remove_dir_all(root).unwrap();
    }
}

pub(crate) async fn execute_job(
    job: JpegJob,
    control: &BatchControl,
    child_cancel: &AtomicBool,
    tools: &JpegTools<'_>,
    timeout: Duration,
    budget: &crate::resource_estimate::ResourceBudget,
    reserves: ResourceReserves,
    failure: &Mutex<Option<String>>,
    retry: Option<RenameRetry<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> Outcome<JpegReceipt, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("source")
        .to_owned();
    let result = async {
        if control.is_cancelled() || child_cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        if !job.source.is_absolute()
            || !job.destination.is_absolute()
            || !job.journal_dir.is_absolute()
            || !job.reconstruction_root.is_absolute()
            || !job
                .source
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| {
                    matches!(
                        s.to_ascii_lowercase().as_str(),
                        "jpg" | "jpeg" | "jpe" | "jfif"
                    )
                })
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid JPEG conversion request",
            ));
        }
        let directory = job
            .destination
            .parent()
            .ok_or_else(|| io::Error::other("Output directory missing"))?;
        let mut estimate = crate::resource_estimate::estimate(
            job.expected_identity.size,
            reserves.job_memory_mib(),
            None,
        )
        .map_err(io::Error::other)?;
        estimate.output_bytes = estimate.output_bytes.max(1024 * 1024);
        let _reservation = budget.reserve(estimate, child_cancel, |needed, active| {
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
            resource_monitor::probe_resources(
                directory,
                &job.reconstruction_root,
                needed,
                active,
                reserves,
            )
        })?;
        let converted = convert_jpeg_lossless_with_limit(
            &job.source,
            directory,
            &job.journal_dir,
            tools.encoder,
            tools.decoder,
            child_cancel,
            timeout,
            &job.expected_identity,
            Some(estimate.output_bytes),
        )?;
        if control.is_cancelled() || child_cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        drop(_reservation);
        let converted = converted.for_publication(child_cancel).await?;
        let commit = commit_png_with_policy(
            converted,
            &job.source,
            &job.destination,
            child_cancel,
            retry,
            timestamps,
        )?;
        Ok(JpegReceipt { commit })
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
        .and_then(|guard| guard.clone())
    {
        return Outcome::Fatal(io::Error::other(format!(
            "Resource monitoring stopped the batch: {reason}"
        )));
    }
    match result {
        Ok(receipt) => {
            let destination = receipt.commit.destination.clone();
            Outcome::Success {
                value: receipt,
                record: json!({"name":name,"status":"success","outputPath":destination,"encoding":"lossless-jpeg-transcode"}),
            }
        }
        Err(_) if child_cancel.load(Ordering::Relaxed) || control.is_cancelled() => {
            Outcome::Cancelled
        }
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Outcome::Cancelled,
        Err(error) => Outcome::Failure {
            record: json!({"name":name,"status":"error","message":error.to_string()}),
            error,
        },
    }
}
