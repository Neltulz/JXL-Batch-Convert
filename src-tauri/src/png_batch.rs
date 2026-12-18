//! Experimental, private verified PNG batch foundation. No IPC or original
//! actions. Callers must supply trusted tool paths and run on a worker thread.

use crate::{
    batch_scheduler::{BatchControl, BatchEvent, BatchResults},
    checkpoint::QueueCheckpoint,
    checkpointed_batch::{self, BatchError, Completed, Outcome},
    output_commit::{commit_png_with_policy, CommitReceipt, RenameRetry},
    pixel_conversion::{convert_png_with_limit, PngEncoding, Tools},
    resource_monitor::{self, ResourceReserves},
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
pub struct PngJob {
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub journal_dir: PathBuf,
    pub expected_identity: SourceIdentity,
}

#[allow(dead_code)] // The private batch service returns this report for its callers and tests.
pub struct PngBatchReport {
    pub results: BatchResults<Completed<Option<CommitReceipt>>, BatchError<io::Error>>,
    pub resource_error: Option<String>,
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{
        batch_scheduler::JobResult,
        checkpoint::{Checkpoint, QueueState},
        output_commit::review_intent,
    };
    use std::{collections::BTreeMap, fs, path::Path};

    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0, 0, 0, 12,
        73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0,
        0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    #[test]
    fn early_probe_failure_is_reported_without_starting_a_job() {
        let root = std::env::temp_dir().join(format!("jxl-probe-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, PNG).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let identity =
            crate::source_identity::SourceSnapshot::capture(&source, &AtomicBool::new(false))
                .unwrap()
                .identity;
        let store = QueueCheckpoint::new(root.join("checkpoint.json"));
        store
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
        let job = PngJob {
            id: id.clone(),
            source: source.clone(),
            destination: root.join("source.jxl"),
            journal_dir: root.join("journal"),
            expected_identity: identity,
        };
        let control = BatchControl::new();
        control.set_paused(true);
        let tool = root.join("unused.exe");
        let report = run_with_probe(
            vec![job],
            1,
            &control,
            &store,
            &Tools {
                encoder: &tool,
                decoder: &tool,
                inspector: &tool,
            },
            &AtomicBool::new(false),
            Duration::from_secs(3),
            ResourceReserves::new(333, 777).unwrap(),
            &PngEncoding::default(),
            |_| {},
            |_, limits| {
                assert_eq!(limits.disk_mib(), 333);
                assert_eq!(limits.memory_mib(), 777);
                Err(io::Error::other("simulated missing resource probe"))
            },
        )
        .unwrap();
        assert!(report.results.cancelled);
        assert!(report.results.items[0].is_none());
        assert!(report
            .resource_error
            .unwrap()
            .contains("simulated missing resource probe"));
        assert_eq!(
            store.read().unwrap().unwrap().states[&id],
            QueueState::Pending
        );
        assert_eq!(fs::read(&source).unwrap(), PNG);
        assert!(!root.join("source.jxl").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_live_probe_cancels_tool_and_retains_original_and_owned_stage() {
        let root = std::env::temp_dir().join(format!("jxl-monitor-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("original.png");
        fs::write(&source, PNG).unwrap();
        let stage =
            crate::output_transaction::StagedOutput::create(&root, &root.join("journal")).unwrap();
        fs::write(stage.path(), b"partial staged output").unwrap();
        let done = AtomicBool::new(false);
        let child_cancel = AtomicBool::new(false);
        let external_cancel = AtomicBool::new(false);
        let control = BatchControl::new();
        let failure = Mutex::new(None);
        let start = std::time::Instant::now();
        let powershell = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap()
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        std::thread::scope(|scope| {
            scope.spawn(|| {
                resource_monitor::monitor(
                    &done,
                    &child_cancel,
                    &external_cancel,
                    &control,
                    &failure,
                    || {
                        if start.elapsed() >= Duration::from_millis(150) {
                            Err(io::Error::other("simulated resource probe failure"))
                        } else {
                            Ok(())
                        }
                    },
                )
            });
            let result = crate::process_runner::run_tool(
                &powershell,
                &[
                    "-NoProfile".into(),
                    "-Command".into(),
                    "Start-Sleep -Seconds 30".into(),
                ],
                &child_cancel,
                Duration::from_secs(10),
            );
            done.store(true, Ordering::Release);
            assert!(matches!(
                result,
                Err(crate::process_runner::ToolError::Cancelled)
            ));
        });
        assert!(control.is_cancelled());
        assert!(failure
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .contains("simulated"));
        assert_eq!(fs::read(&source).unwrap(), PNG);
        assert_eq!(fs::read(stage.path()).unwrap(), b"partial staged output");
        drop(stage);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mixed_batch_retains_originals_and_checkpoint_supports_review() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (encoder, decoder, inspector) = (
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if !encoder.is_file() || !decoder.is_file() || !inspector.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-png-batch-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let good = root.join("good.png");
        let bad = root.join("bad.png");
        fs::write(&good, PNG).unwrap();
        fs::write(&bad, b"not a PNG").unwrap();
        let good_id = uuid::Uuid::new_v4().to_string();
        let bad_id = uuid::Uuid::new_v4().to_string();
        let store = QueueCheckpoint::new(root.join("checkpoint.json"));
        store
            .begin(Checkpoint {
                version: 1,
                settings: serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap(),
                files: vec![
                    json!({"id":good_id,"path":good,"name":"good.png","directory":root,"extension":".png","size":PNG.len()}),
                    json!({"id":bad_id,"path":bad,"name":"bad.png","directory":root,"extension":".png","size":9}),
                ],
                states: [
                    (good_id.clone(), QueueState::Pending),
                    (bad_id.clone(), QueueState::Pending),
                ]
                .into(),
                modified: BTreeMap::new(),
                results: BTreeMap::new(),
                identities: BTreeMap::new(),
            })
            .unwrap();
        let jobs = vec![
            PngJob {
                id: good_id.clone(),
                source: good.clone(),
                destination: root.join("good.jxl"),
                journal_dir: root.join("journal"),
                expected_identity: crate::source_identity::SourceSnapshot::capture(
                    &good,
                    &AtomicBool::new(false),
                )
                .unwrap()
                .identity,
            },
            PngJob {
                id: bad_id.clone(),
                source: bad.clone(),
                destination: root.join("bad.jxl"),
                journal_dir: root.join("journal"),
                expected_identity: crate::source_identity::SourceSnapshot::capture(
                    &bad,
                    &AtomicBool::new(false),
                )
                .unwrap()
                .identity,
            },
        ];
        let results = run(
            jobs,
            2,
            &BatchControl::new(),
            &store,
            &Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &AtomicBool::new(false),
            Duration::from_secs(30),
            ResourceReserves::default(),
            &PngEncoding::default(),
            |_| {},
        )
        .unwrap();
        let receipt = match results.results.items.into_iter().next().unwrap().unwrap() {
            JobResult::Success(Completed::Success(Some(receipt))) => receipt,
            _ => panic!("good file failed"),
        };
        assert!(
            review_intent(&receipt.intent_path)
                .unwrap()
                .completion_marker_present
        );
        let saved = QueueCheckpoint::new(root.join("checkpoint.json"))
            .read()
            .unwrap()
            .unwrap();
        assert_eq!(saved.states[&good_id], QueueState::Succeeded);
        assert_eq!(saved.states[&bad_id], QueueState::Failed);
        assert_eq!(saved.results[&bad_id]["status"], "error");
        let assessment = crate::queue_recovery::assess(
            &serde_json::to_vec(&saved).unwrap(),
            &std::collections::HashMap::new(),
        )
        .unwrap();
        assert!(assessment.entries.iter().all(
            |entry| entry.disposition == crate::queue_recovery::Disposition::CompletedForReview
        ));
        assert_eq!(fs::read(&good).unwrap(), PNG);
        assert_eq!(fs::read(&bad).unwrap(), b"not a PNG");
        assert!(!root.join("bad.jxl").exists());
        fs::remove_dir_all(root).unwrap();
    }
}

/// Only explicitly tagged, simple 8-bit RGB PNGs are accepted by convert_png.
/// Publication is no-clobber and originals are always retained. A commit error
/// can occur after publication; its journal must be reviewed, never retried
/// blindly. Recovery and destructive operations remain the caller's responsibility.
pub fn run<G: FnMut(BatchEvent)>(
    jobs: Vec<PngJob>,
    workers: usize,
    control: &BatchControl,
    checkpoint: &QueueCheckpoint,
    tools: &Tools<'_>,
    cancel: &AtomicBool,
    timeout: Duration,
    reserves: ResourceReserves,
    encoding: &PngEncoding,
    event: G,
) -> Result<PngBatchReport, &'static str> {
    run_with_probe(
        jobs,
        workers,
        control,
        checkpoint,
        tools,
        cancel,
        timeout,
        reserves,
        encoding,
        event,
        resource_monitor::live_probe,
    )
}

fn run_with_probe<
    G: FnMut(BatchEvent),
    P: Fn(&[PathBuf], ResourceReserves) -> io::Result<()> + Sync,
>(
    jobs: Vec<PngJob>,
    workers: usize,
    control: &BatchControl,
    checkpoint: &QueueCheckpoint,
    tools: &Tools<'_>,
    cancel: &AtomicBool,
    timeout: Duration,
    reserves: ResourceReserves,
    encoding: &PngEncoding,
    event: G,
    probe: P,
) -> Result<PngBatchReport, &'static str> {
    let paths: std::collections::HashSet<_> = jobs
        .iter()
        .flat_map(|job| {
            [
                job.destination
                    .parent()
                    .unwrap_or(&job.destination)
                    .to_owned(),
                job.journal_dir.clone(),
            ]
        })
        .collect();
    let paths: Vec<_> = paths.into_iter().collect();
    let child_cancel = AtomicBool::new(false);
    let finished = AtomicBool::new(false);
    let failure = Mutex::new(None);
    let results = std::thread::scope(|scope| {
        scope.spawn(|| {
            resource_monitor::monitor(&finished, &child_cancel, cancel, control, &failure, || {
                probe(&paths, reserves)
            })
        });
        let _stop_monitor = resource_monitor::StopMonitor(&finished);
        let items = jobs.into_iter().map(|job| (job.id.clone(), job)).collect();
        let budget = crate::resource_estimate::ResourceBudget::default();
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
                    encoding,
                    &budget,
                    reserves,
                    &failure,
                    None,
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
    Ok(PngBatchReport {
        results,
        resource_error,
    })
}

pub(crate) struct ComparisonPlan<'a> {
    pub base: &'a std::path::Path,
    pub target: &'a std::path::Path,
    pub checkpoint: &'a QueueCheckpoint,
    pub id: &'a str,
    pub rename_new: bool,
}

pub(crate) async fn execute_job(
    job: PngJob,
    control: &BatchControl,
    child_cancel: &AtomicBool,
    tools: &Tools<'_>,
    timeout: Duration,
    encoding: &PngEncoding,
    budget: &crate::resource_estimate::ResourceBudget,
    reserves: ResourceReserves,
    failure: &Mutex<Option<String>>,
    retry: Option<RenameRetry<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
    comparison: Option<ComparisonPlan<'_>>,
) -> Outcome<Option<CommitReceipt>, io::Error> {
    let name = job
        .source
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("source")
        .to_owned();
    match crate::output_collision::should_skip(&job.destination) {
        Ok(true) if retry.is_none() => {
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
        Ok(_) => {}
    }
    let result = async {
        if child_cancel.load(Ordering::Relaxed) || control.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        let directory = job.destination.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Output directory missing")
        })?;
        let is_jxl = job.source.extension().and_then(|v| v.to_str()).is_some_and(|v| v.eq_ignore_ascii_case("jxl"));
        let (dimensions, assumed_srgb) = if is_jxl {
            (crate::pixel_conversion::jxl_properties(&job.source, &job.expected_identity, tools.inspector, child_cancel, timeout)?, false)
        } else {
            crate::pixel_conversion::png_properties(&job.source, &job.expected_identity, child_cancel, encoding.assumes_untagged_srgb())?
        };
        let mut estimate = crate::resource_estimate::estimate(
            job.expected_identity.size,
            reserves.job_memory_mib(),
            Some(dimensions),
        )
        .map_err(io::Error::other)?;
        estimate.output_bytes = estimate.output_bytes.max(1024 * 1024);
        if comparison.is_some() { estimate.output_bytes = estimate.output_bytes.saturating_mul(2); }
        let _reservation = budget.reserve(estimate, child_cancel, |needed, active| {
            if control.is_cancelled() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Batch cancelled",
                ));
            }
            resource_monitor::probe_resources(directory, &job.journal_dir, needed, active, reserves)
        })?;
        let stage = if is_jxl {
            crate::pixel_conversion::convert_jxl_with_limit(&job.source, directory, &job.journal_dir,
                Tools { encoder: tools.encoder, decoder: tools.decoder, inspector: tools.inspector },
                child_cancel, timeout, &job.expected_identity, encoding, Some(estimate.output_bytes))?
        } else { convert_png_with_limit(
            &job.source,
            directory,
            &job.journal_dir,
            Tools {
                encoder: tools.encoder,
                decoder: tools.decoder,
                inspector: tools.inspector,
            },
            child_cancel,
            timeout,
            Some(&job.expected_identity),
            encoding,
            Some(estimate.output_bytes),
        )? };
        if child_cancel.load(Ordering::Relaxed) || control.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled",
            ));
        }
        let mut winning_lossless = false;
        let mut destination = job.destination.clone();
        let mut selected = stage;
        if let Some(plan) = comparison.as_ref() {
            let mut lossless_settings = encoding.encoder().clone();
            lossless_settings.distance = 0.0;
            lossless_settings.math_mode = "modular".into();
            lossless_settings.noise = false;
            lossless_settings.output_bit_depth = crate::encoder_arguments::OutputBitDepth::Auto;
            lossless_settings.alpha_distance = 0.0;
            lossless_settings.keep_invisible = true;
            let lossless = PngEncoding::new(lossless_settings, encoding.threads())?.with_untagged_srgb(encoding.assumes_untagged_srgb());
            let tools_for_candidate = Tools { encoder: tools.encoder, decoder: tools.decoder, inspector: tools.inspector };
            let alternative = if is_jxl {
                crate::pixel_conversion::convert_jxl_with_limit(&job.source, directory, &job.journal_dir,
                    tools_for_candidate, child_cancel, timeout, &job.expected_identity, &lossless, Some(estimate.output_bytes / 2))?
            } else {
                convert_png_with_limit(&job.source, directory, &job.journal_dir,
                    tools_for_candidate, child_cancel, timeout, Some(&job.expected_identity), &lossless, Some(estimate.output_bytes / 2))?
            };
            if alternative.output_bytes() <= selected.output_bytes() {
                winning_lossless = true;
                destination = plan.target.to_owned();
                if destination != job.destination {
                    if !plan.rename_new && crate::output_collision::should_skip(&destination)? {
                        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "The lossless comparison output already exists."));
                    }
                    plan.checkpoint.revise_active_output(plan.id, &job.destination, &destination)?;
                }
                selected.discard()?;
                selected = alternative;
            } else {
                alternative.discard()?;
            }
        }
        drop(_reservation);
        let selected = selected.for_publication(child_cancel).await?;
        let receipt = if winning_lossless {
            let plan = comparison.as_ref().expect("comparison exists");
            let mut update = |old: &std::path::Path, new: &std::path::Path| {
                plan.checkpoint.revise_active_output(plan.id, old, new)
            };
            let alt_retry = if plan.rename_new {
                Some(RenameRetry { base: plan.base, checkpoint_update: &mut update })
            } else { None };
            commit_png_with_policy(selected, &job.source, &destination, child_cancel, alt_retry, timestamps)?
        } else {
            commit_png_with_policy(selected, &job.source, &destination, child_cancel, retry, timestamps)?
        };
        Ok((receipt, assumed_srgb, winning_lossless))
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
        Ok((receipt, assumed_srgb, winning_lossless)) => {
            let destination = receipt.destination.clone();
            let message = if winning_lossless {
                "Pixel lossless was selected because its file was the same size as or smaller than the near-lossless file."
            } else {
                "Converted."
            };
            Outcome::Success {
                value: Some(receipt),
                record: json!({"name":name,"status":"success", "outputPath":destination, "sourceColor": if assumed_srgb { "sRGB-assumed" } else { "sRGB" }, "comparisonWon": winning_lossless, "message": message}),
            }
        }
        Err(_) if child_cancel.load(Ordering::Relaxed) || control.is_cancelled() => {
            Outcome::Cancelled
        }
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Outcome::Cancelled,
        Err(error) => Outcome::Failure {
            record: json!({"name":name,"status":"error", "message":error.to_string()}),
            error,
        },
    }
}
