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
            let (state, record, outcome) = match work(item, control) {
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
                    let outcome =
                        if record.get("status").and_then(Value::as_str) == Some("needs-review") {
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
            if let Err(error) = checkpoint.record_result(&id, record, state) {
                control.cancel();
                return WorkOutcome::Fatal(BatchError::Checkpoint(error));
            }
            outcome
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
