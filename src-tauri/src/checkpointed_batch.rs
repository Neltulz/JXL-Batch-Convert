//! Durable scheduling adapter. This module does not run encoders, publish files,
//! authorize original-file actions, or expose IPC. Run it on a blocking worker.

use crate::batch_scheduler::{self, BatchControl, BatchEvent, BatchResults, WorkOutcome};
use crate::checkpoint::{QueueCheckpoint, QueueState};
use serde_json::Value;
use std::io;

/// A terminal result includes the exact checkpoint record to persist before the
/// caller receives the outcome. Its status must match the chosen variant.
pub enum Outcome<R, E> {
    Success { value: R, record: Value },
    Skipped { value: R, record: Value },
    Failure { error: E, record: Value },
    Fatal(E),
    Cancelled,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch_scheduler::JobResult;
    use crate::checkpoint::Checkpoint;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fixture(count: usize) -> (TempDir, Arc<QueueCheckpoint>, Vec<(String, usize)>) {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = TempDir(std::env::temp_dir().join(format!(
            "jxl-batch-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        std::fs::create_dir(&dir.0).unwrap();
        let store = Arc::new(QueueCheckpoint::new(dir.0.join("queue.json")));
        let items: Vec<_> = (0..count)
            .map(|n| (format!("00000000-0000-4000-8000-{n:012x}"), n))
            .collect();
        let checkpoint = Checkpoint {
            version: 1,
            settings: json!({}),
            files: items
                .iter()
                .map(|(id, _)| json!({"id":id,"path":"source"}))
                .collect(),
            states: items
                .iter()
                .map(|(id, _)| (id.clone(), QueueState::Pending))
                .collect(),
            modified: BTreeMap::new(),
            results: BTreeMap::new(),
            identities: BTreeMap::new(),
        };
        store.begin(checkpoint).unwrap();
        (dir, store, items)
    }

    #[test]
    fn publication_waits_for_all_preparations_and_reports_original_indices() {
        let (_dir, store, items) = fixture(9);
        let ids: Vec<_> = items.iter().map(|(id, _)| id.clone()).collect();
        let staged = AtomicUsize::new(0);
        let mut observed = Vec::new();
        let mut progress = Vec::new();
        let result = run_phased_observed(
            items,
            2,
            &BatchControl::new(),
            &store,
            |index, _| {
                let saved = store.read().unwrap().unwrap();
                assert_eq!(saved.states[&ids[index]], QueueState::Active);
                assert!(!saved.states.values().any(|s| *s == QueueState::Succeeded));
                staged.fetch_add(1, Ordering::SeqCst);
                match index {
                    1 => Err(Outcome::Skipped {
                        value: index,
                        record: json!({"name":"source","status":"skipped"}),
                    }),
                    3 => Err(Outcome::Failure {
                        error: (),
                        record: json!({"name":"source","status":"error"}),
                    }),
                    _ => Ok(index),
                }
            },
            |id, index, _| {
                assert_eq!(staged.load(Ordering::SeqCst), 9);
                assert_eq!(id, ids[index]);
                assert_eq!(
                    store.read().unwrap().unwrap().states[id],
                    QueueState::Active
                );
                Outcome::Success {
                    value: index,
                    record: json!({"name":"source","status":"success"}),
                }
            },
            |notice| match notice {
                CheckpointNotice::Result { index, .. } => {
                    assert!(store
                        .read()
                        .unwrap()
                        .unwrap()
                        .results
                        .contains_key(&ids[index]));
                    observed.push(index);
                }
                CheckpointNotice::Progress(event) => progress.push(event),
            },
        )
        .unwrap();
        assert!(!result.cancelled);
        observed.sort();
        assert_eq!(observed, (0..9).collect::<Vec<_>>());
        let preparations: Vec<_> = progress
            .iter()
            .filter_map(|e| match e {
                BatchEvent::Staging {
                    completed,
                    total: 9,
                } => Some(*completed),
                _ => None,
            })
            .collect();
        assert_eq!(preparations, (1..=9).collect::<Vec<_>>());
        let mut active = std::collections::HashMap::new();
        let mut published = Vec::new();
        for event in &progress {
            match *event {
                BatchEvent::JobPhaseStarted { index, phase } => {
                    assert!(active.insert(index, phase).is_none());
                    if phase == batch_scheduler::JobPhase::Publishing {
                        published.push(index);
                    }
                }
                BatchEvent::JobPhaseEnded { index } => {
                    assert!(active.remove(&index).is_some());
                }
                BatchEvent::Staging { completed: 9, .. } => assert!(active.is_empty()),
                _ => {}
            }
        }
        assert!(active.is_empty());
        published.sort_unstable();
        assert_eq!(published, vec![0, 2, 4, 5, 6, 7, 8]);
        assert_eq!(progress[0], BatchEvent::Started { total: 9 });
        assert_eq!(
            progress.last(),
            Some(&BatchEvent::Finished {
                total: 9,
                completed: 9,
                cancelled: false
            })
        );
        for (index, item) in result.items.into_iter().enumerate() {
            match index {
                1 => assert!(matches!(
                    item,
                    Some(JobResult::Success(Completed::Skipped(1)))
                )),
                3 => assert!(matches!(
                    item,
                    Some(JobResult::Failure(BatchError::Work(())))
                )),
                _ => assert!(
                    matches!(item,Some(JobResult::Success(Completed::Success(i))) if i==index)
                ),
            }
        }
    }

    #[test]
    fn cancellation_after_staging_keeps_claimed_jobs_active_and_unpublished() {
        let (_dir, store, items) = fixture(4);
        let result = run_phased_observed(
            items,
            1,
            &BatchControl::new(),
            &store,
            |index, control| {
                if index == 3 {
                    control.cancel();
                }
                Ok(index)
            },
            |_, _, _| -> Outcome<(), ()> { panic!("cancelled batch must not publish") },
            |_| {},
        )
        .unwrap();
        assert!(result.cancelled);
        assert!(result
            .items
            .iter()
            .all(|item| matches!(item, Some(JobResult::Cancelled))));
        let saved = store.read().unwrap().unwrap();
        assert!(saved.results.is_empty());
        assert!(saved.states.values().all(|s| *s == QueueState::Active));
    }

    #[test]
    fn concurrent_jobs_persist_before_work_and_before_finished_events() {
        let (_dir, store, items) = fixture(20);
        let ids: Vec<_> = items.iter().map(|(id, _)| id.clone()).collect();
        let result = run(
            items,
            4,
            &BatchControl::new(),
            &store,
            |index, _| {
                let saved = store.read().unwrap().unwrap();
                assert_eq!(saved.states[&ids[index]], QueueState::Active);
                Outcome::<_, ()>::Success {
                    value: index,
                    record: json!({"name":"source","status":"success"}),
                }
            },
            |event| {
                if let BatchEvent::JobFinished { index, .. } = event {
                    let saved = store.read().unwrap().unwrap();
                    assert_eq!(saved.states[&ids[index]], QueueState::Succeeded);
                    assert_eq!(saved.results[&ids[index]]["status"], "success");
                }
                assert!(!matches!(event, BatchEvent::JobStarted { .. }));
            },
        )
        .unwrap();
        assert!(!result.cancelled);
        for (n, item) in result.items.into_iter().enumerate() {
            assert!(
                matches!(item, Some(JobResult::Success(Completed::Success(value))) if value == n)
            );
        }
    }

    #[test]
    fn checkpoint_error_stops_future_jobs_without_acknowledging_success() {
        let (_dir, store, items) = fixture(8);
        let id = items[0].0.clone();
        let calls = AtomicUsize::new(0);
        let result = run(
            items,
            1,
            &BatchControl::new(),
            &store,
            |_, _| {
                calls.fetch_add(1, Ordering::SeqCst);
                // A mismatched record is rejected; active remains durable.
                Outcome::<_, ()>::Success {
                    value: (),
                    record: json!({"name":"source","status":"error"}),
                }
            },
            |_| {},
        )
        .unwrap();
        assert!(result.cancelled);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(matches!(
            result.items[0],
            Some(JobResult::Fatal(BatchError::Checkpoint(_)))
        ));
        assert!(result.items[1..].iter().all(Option::is_none));
        let saved = store.read().unwrap().unwrap();
        assert_eq!(saved.states[&id], QueueState::Active);
        assert!(!saved.results.contains_key(&id));
    }
    #[test]
    fn uncertain_publication_is_durable_even_when_cancellation_is_requested() {
        let (_dir, store, items) = fixture(1);
        let id = items[0].0.clone();
        let result = run(items, 1, &BatchControl::new(), &store, |_, control| {
            control.cancel();
            Outcome::<(), _>::Failure { error: io::Error::other("uncertain"), record: json!({"name":"source","status":"needs-review","reviewIssue":"output-uncertain","outputPath":"candidate.jxl","message":"Inspect output"}) }
        }, |_| {}).unwrap();
        assert!(matches!(
            result.items[0],
            Some(JobResult::Failure(BatchError::Review { .. }))
        ));
        let saved = store.read().unwrap().unwrap();
        assert_eq!(saved.states[&id], QueueState::Failed);
        assert_eq!(saved.results[&id]["reviewIssue"], "output-uncertain");
    }
    #[test]
    fn terminal_results_are_live_durable_once_and_cancel_leaves_unclaimed_pending() {
        use std::sync::{mpsc, Barrier};
        use std::time::Duration;
        let (_dir, store, items) = fixture(3);
        let ids: Vec<_> = items.iter().map(|(id, _)| id.clone()).collect();
        let control = BatchControl::new();
        let worker_control = control.clone();
        let worker_store = store.clone();
        let barrier = Arc::new(Barrier::new(2));
        let worker_barrier = barrier.clone();
        let (send, receive) = mpsc::channel();
        let task = std::thread::spawn(move || {
            run_observed(
                items,
                2,
                &worker_control,
                &worker_store,
                |index, control| {
                    worker_barrier.wait();
                    if index == 0 {
                        control.set_paused(true);
                        Outcome::<_, ()>::Success {
                            value: index,
                            record: json!({"name":"source","status":"success"}),
                        }
                    } else {
                        while !control.is_cancelled() {
                            std::thread::yield_now();
                        }
                        Outcome::Cancelled
                    }
                },
                |notice| {
                    if let CheckpointNotice::Result { index, .. } = notice {
                        send.send(index).unwrap();
                    }
                },
            )
            .unwrap()
        });
        assert_eq!(receive.recv_timeout(Duration::from_secs(3)).unwrap(), 0);
        assert_eq!(
            store.read().unwrap().unwrap().states[&ids[0]],
            QueueState::Succeeded
        );
        control.cancel();
        let result = task.join().unwrap();
        let remaining: Vec<_> = receive.into_iter().collect();
        assert_eq!(remaining, vec![1]);
        assert!(result.items[2].is_none());
        assert_eq!(
            store.read().unwrap().unwrap().states[&ids[2]],
            QueueState::Pending
        );
    }
    #[test]
    fn review_records_are_preserved_in_live_result_after_checkpoint() {
        let (_dir, store, items) = fixture(1);
        let id = items[0].0.clone();
        let mut seen = 0;
        let result=run_observed(items,1,&BatchControl::new(),&store,|_,_|Outcome::<(),_>::Failure {error:io::Error::other("review"),record:json!({"name":"source","status":"needs-review","reviewIssue":"iff-unknown-color","message":"Choose color"})},|notice|if let CheckpointNotice::Result {result,..}=notice {
            seen+=1;assert!(matches!(result,JobResult::Failure(BatchError::Review {record,..}) if record["reviewIssue"]=="iff-unknown-color" && record["message"]=="Choose color"));
            assert_eq!(store.read().unwrap().unwrap().results[&id]["status"],"needs-review");
        }).unwrap();
        assert_eq!(seen, 1);
        assert!(!result.cancelled);
    }
}

#[derive(Debug)]
pub enum BatchError<E> {
    Checkpoint(io::Error),
    Work(E),
    Review { error: E, record: Value },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Completed<R> {
    Success(R),
    Skipped(R),
}
pub enum CheckpointNotice<'a, R, E> {
    Progress(BatchEvent),
    Result {
        index: usize,
        result: &'a batch_scheduler::JobResult<Completed<R>, BatchError<E>>,
    },
}

/// Each item must have a distinct ID present as pending in the checkpoint.
/// Active is persisted before invoking work. Completed results are persisted
/// before the scheduler acknowledges them. Fatal/cancelled/panicked jobs remain
/// active for conservative recovery. A checkpoint error cancels new claims and
/// the scheduler joins every already-claimed worker before returning.
///
/// `JobStarted` is suppressed: the underlying scheduler emits it before this
/// adapter can persist active state. JobFinished can describe a fatal or
/// cancelled job and must not be interpreted as a successful conversion.
pub fn run<T, R, E, F, G>(
    items: Vec<(String, T)>,
    max_workers: usize,
    control: &BatchControl,
    checkpoint: &QueueCheckpoint,
    work: F,
    mut event: G,
) -> Result<BatchResults<Completed<R>, BatchError<E>>, &'static str>
where
    T: Send,
    R: Send,
    E: Send,
    F: Fn(T, &BatchControl) -> Outcome<R, E> + Sync,
    G: FnMut(BatchEvent),
{
    run_observed(items, max_workers, control, checkpoint, work, |notice| {
        if let CheckpointNotice::Progress(next) = notice {
            event(next)
        }
    })
}
pub fn run_observed<T, R, E, F, G>(
    items: Vec<(String, T)>,
    max_workers: usize,
    control: &BatchControl,
    checkpoint: &QueueCheckpoint,
    work: F,
    mut observer: G,
) -> Result<BatchResults<Completed<R>, BatchError<E>>, &'static str>
where
    T: Send,
    R: Send,
    E: Send,
    F: Fn(T, &BatchControl) -> Outcome<R, E> + Sync,
    G: for<'a> FnMut(CheckpointNotice<'a, R, E>),
{
    batch_scheduler::run_observed(
        items,
        max_workers,
        control,
        |(id, item), control| {
            if let Err(error) = checkpoint.set_state(&id, QueueState::Active) {
                control.cancel();
                return WorkOutcome::Fatal(BatchError::Checkpoint(error));
            }
            if control.is_cancelled() {
                return WorkOutcome::Cancelled;
            }
            persist(checkpoint, &id, control, work(item, control))
        },
        |notice| match notice {
            batch_scheduler::SchedulerNotice::Progress(next)
                if !matches!(next, BatchEvent::JobStarted { .. }) =>
            {
                observer(CheckpointNotice::Progress(next))
            }
            batch_scheduler::SchedulerNotice::Progress(_) => {}
            batch_scheduler::SchedulerNotice::Result { index, result } => {
                observer(CheckpointNotice::Result { index, result })
            }
        },
    )
}

fn persist<R, E>(
    checkpoint: &QueueCheckpoint,
    id: &str,
    control: &BatchControl,
    result: Outcome<R, E>,
) -> WorkOutcome<Completed<R>, BatchError<E>> {
    let (state, record, outcome) = match result {
        Outcome::Success { value, record } => (
            QueueState::Succeeded,
            record,
            WorkOutcome::Success(Completed::Success(value)),
        ),
        Outcome::Skipped { value, record } => (
            QueueState::Skipped,
            record,
            WorkOutcome::Success(Completed::Skipped(value)),
        ),
        Outcome::Failure { error, record } => {
            let outcome = if record.get("status").and_then(Value::as_str) == Some("needs-review") {
                BatchError::Review {
                    error,
                    record: record.clone(),
                }
            } else {
                BatchError::Work(error)
            };
            (QueueState::Failed, record, WorkOutcome::Failure(outcome))
        }
        Outcome::Fatal(error) => return WorkOutcome::Fatal(BatchError::Work(error)),
        Outcome::Cancelled => return WorkOutcome::Cancelled,
    };
    if let Err(error) = checkpoint.record_result(id, record, state) {
        control.cancel();
        return WorkOutcome::Fatal(BatchError::Checkpoint(error));
    }
    outcome
}

/// Stage with bounded concurrency, drain every worker, then publish the staged
/// values. Stages remain Active throughout the gap. A prepare error is a skip,
/// file failure, cancellation or fatal error, never a successful publication.
/// Both passes share one progress stream and the original input indices.
pub(crate) fn run_phased_observed<T, P, R, E, F, H, G>(
    items: Vec<(String, T)>,
    max_workers: usize,
    control: &BatchControl,
    checkpoint: &QueueCheckpoint,
    prepare: F,
    publish: H,
    mut observer: G,
) -> Result<BatchResults<Completed<R>, BatchError<E>>, &'static str>
where
    T: Send,
    P: Send,
    R: Send,
    E: Send,
    F: Fn(T, &BatchControl) -> Result<P, Outcome<R, E>> + Sync,
    H: Fn(&str, P, &BatchControl) -> Outcome<R, E> + Sync,
    G: for<'a> FnMut(CheckpointNotice<'a, R, E>),
{
    use batch_scheduler::{JobPhase, JobResult, SchedulerNotice};
    let total = items.len();
    if max_workers == 0 {
        return Err("A batch requires at least one worker");
    }
    observer(CheckpointNotice::Progress(BatchEvent::Started { total }));
    let mut completed = 0;
    let mut notify = |observer: &mut G, index, result: &JobResult<Completed<R>, BatchError<E>>| {
        observer(CheckpointNotice::Result { index, result });
        completed += 1;
        observer(CheckpointNotice::Progress(BatchEvent::JobFinished {
            index,
            completed,
            total,
        }));
    };
    let staged = batch_scheduler::run_observed(
        items,
        max_workers,
        control,
        |(id, item), control| {
            if let Err(error) = checkpoint.set_state(&id, QueueState::Active) {
                return WorkOutcome::Fatal(BatchError::Checkpoint(error));
            }
            if control.is_cancelled() {
                return WorkOutcome::Cancelled;
            }
            let early = match prepare(item, control) {
                Ok(value) => return WorkOutcome::Success(Ok((id, value))),
                Err(Outcome::Success { .. }) => {
                    return WorkOutcome::Fatal(BatchError::Checkpoint(io::Error::other(
                        "Cannot record success before publication",
                    )))
                }
                Err(early) => early,
            };
            match persist(checkpoint, &id, control, early) {
                WorkOutcome::Success(value) => WorkOutcome::Success(Err(JobResult::Success(value))),
                WorkOutcome::Failure(error) => WorkOutcome::Success(Err(JobResult::Failure(error))),
                WorkOutcome::Fatal(error) => WorkOutcome::Fatal(error),
                WorkOutcome::Cancelled => WorkOutcome::Cancelled,
            }
        },
        |notice| match notice {
            SchedulerNotice::Progress(BatchEvent::JobStarted { index }) => {
                observer(CheckpointNotice::Progress(BatchEvent::JobPhaseStarted {
                    index,
                    phase: JobPhase::Staging,
                }));
            }
            SchedulerNotice::Result { index, result } => {
                observer(CheckpointNotice::Progress(BatchEvent::JobPhaseEnded { index }));
                if let JobResult::Success(Err(result)) = result {
                    notify(&mut observer, index, result);
                }
            }
            SchedulerNotice::Progress(BatchEvent::JobFinished { completed, total, .. }) => {
                observer(CheckpointNotice::Progress(BatchEvent::Staging {
                    completed,
                    total,
                }));
            }
            _ => {}
        },
    )?;
    let mut results = Vec::with_capacity(total);
    let mut indices = Vec::new();
    let mut ready = Vec::new();
    for (index, item) in staged.items.into_iter().enumerate() {
        let terminal = match item {
            None => {
                results.push(None);
                continue;
            }
            Some(JobResult::Success(Ok(stage))) => {
                indices.push(index);
                ready.push(stage);
                results.push(None);
                continue;
            }
            Some(JobResult::Success(Err(result))) => {
                results.push(Some(result));
                continue;
            }
            Some(JobResult::Failure(error)) => JobResult::Failure(error),
            Some(JobResult::Fatal(error)) => JobResult::Fatal(error),
            Some(JobResult::Cancelled) => JobResult::Cancelled,
            Some(JobResult::Panicked) => JobResult::Panicked,
        };
        notify(&mut observer, index, &terminal);
        results.push(Some(terminal));
    }
    let published = batch_scheduler::run_observed(
        ready,
        max_workers,
        control,
        |(id, value), control| persist(checkpoint, &id, control, publish(&id, value, control)),
        |notice| match notice {
            SchedulerNotice::Progress(BatchEvent::JobStarted { index }) => {
                observer(CheckpointNotice::Progress(BatchEvent::JobPhaseStarted {
                    index: indices[index],
                    phase: JobPhase::Publishing,
                }));
            }
            SchedulerNotice::Result { index, result } => {
                let index = indices[index];
                observer(CheckpointNotice::Progress(BatchEvent::JobPhaseEnded { index }));
                notify(&mut observer, index, result);
            }
            _ => {}
        },
    )?;
    for (index, item) in indices.into_iter().zip(published.items) {
        if item.is_none() {
            // Preparation was claimed, but cancellation prevented publication.
            notify(&mut observer, index, &JobResult::Cancelled);
        }
        results[index] = Some(item.unwrap_or(JobResult::Cancelled));
    }
    let cancelled = control.is_cancelled();
    observer(CheckpointNotice::Progress(BatchEvent::Finished {
        completed,
        total,
        cancelled,
    }));
    Ok(BatchResults {
        items: results,
        cancelled,
    })
}
