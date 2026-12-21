//! A file-system independent scheduler. This does not start conversions or
//! authorize actions on source files; callers remain responsible for durable
//! checkpoints, output verification, resource budgets and safe cleanup.

use std::collections::VecDeque;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
use std::thread;

#[derive(Default)]
struct State {
    paused: bool,
    cancelled: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

/// A handle to one batch. Create a new handle for every batch.
#[derive(Clone, Default)]
pub struct BatchControl(Arc<Shared>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl BatchControl {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pausing stops new claims; work already claimed is allowed to finish.
    pub fn set_paused(&self, paused: bool) {
        let mut state = lock(&self.0.state);
        if !state.cancelled {
            state.paused = paused;
            if !paused {
                self.0.changed.notify_all();
            }
        }
    }

    /// Cancellation wakes paused workers and is irreversible for this batch.
    pub fn cancel(&self) {
        let mut state = lock(&self.0.state);
        state.cancelled = true;
        state.paused = false;
        self.0.changed.notify_all();
    }

    pub fn is_cancelled(&self) -> bool {
        lock(&self.0.state).cancelled
    }
}

/// A fatal result stops new work and asks already active work to cancel.
pub enum WorkOutcome<R, E> {
    Success(R),
    Failure(E),
    Fatal(E),
    Cancelled,
}

#[derive(Debug, PartialEq, Eq)]
pub enum JobResult<R, E> {
    Success(R),
    Failure(E),
    Fatal(E),
    Cancelled,
    Panicked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobPhase {
    Staging,
    Publishing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchEvent {
    Preparing { completed: usize, total: usize },
    Started {
        total: usize,
    },
    Staging {
        completed: usize,
        total: usize,
    },
    JobStarted {
        index: usize,
    },
    JobPhaseStarted {
        index: usize,
        phase: JobPhase,
    },
    JobPhaseEnded {
        index: usize,
    },
    JobFinished {
        index: usize,
        completed: usize,
        total: usize,
    },
    Finished {
        completed: usize,
        total: usize,
        cancelled: bool,
    },
}

pub struct BatchResults<R, E> {
    /// Indexed in input order. None means the item was never started.
    pub items: Vec<Option<JobResult<R, E>>>,
    pub cancelled: bool,
}

enum Message<R, E> {
    Started(usize),
    Finished(usize, JobResult<R, E>),
}

pub enum SchedulerNotice<'a, R, E> {
    Progress(BatchEvent),
    Result {
        index: usize,
        result: &'a JobResult<R, E>,
    },
}

/// Run jobs with a bounded number of workers. Events are delivered serially on
/// the calling thread; completed results are returned in input order. A failed
/// individual job does not stop the batch, whereas fatal errors and panics do.
pub fn run<T, R, E, F, G>(
    items: Vec<T>,
    max_workers: usize,
    control: &BatchControl,
    work: F,
    mut event: G,
) -> Result<BatchResults<R, E>, &'static str>
where
    T: Send,
    R: Send,
    E: Send,
    F: Fn(T, &BatchControl) -> WorkOutcome<R, E> + Sync,
    G: FnMut(BatchEvent),
{
    run_observed(items, max_workers, control, work, |notice| {
        if let SchedulerNotice::Progress(next) = notice {
            event(next)
        }
    })
}

/// Terminal-result observations happen on the same consumer thread immediately
/// before the corresponding progress event, and exactly once per claimed job.
pub fn run_observed<T, R, E, F, G>(
    items: Vec<T>,
    max_workers: usize,
    control: &BatchControl,
    work: F,
    mut observer: G,
) -> Result<BatchResults<R, E>, &'static str>
where
    T: Send,
    R: Send,
    E: Send,
    F: Fn(T, &BatchControl) -> WorkOutcome<R, E> + Sync,
    G: for<'a> FnMut(SchedulerNotice<'a, R, E>),
{
    if max_workers == 0 {
        return Err("A batch requires at least one worker");
    }
    let total = items.len();
    let queue = Mutex::new(items.into_iter().enumerate().collect::<VecDeque<_>>());
    let mut results = std::iter::repeat_with(|| None)
        .take(total)
        .collect::<Vec<_>>();
    let mut completed = 0;
    // If an observer panics, stop admitting work, drain active workers, and
    // only then resume unwinding. Never leave a worker behind to touch files.
    let mut observer_panic = catch_unwind(AssertUnwindSafe(|| {
        observer(SchedulerNotice::Progress(BatchEvent::Started { total }))
    }))
    .err();
    if observer_panic.is_some() {
        control.cancel();
    }
    thread::scope(|scope| {
        let (sender, receiver) = mpsc::sync_channel::<Message<R, E>>(128);
        for _ in 0..max_workers.min(total) {
            let sender = sender.clone();
            let queue = &queue;
            let work = &work;
            scope.spawn(move || loop {
                // Both pause/cancel and queue claims are serialized by the
                // control lock, so no new claim can occur after either returns.
                let mut state = lock(&control.0.state);
                while state.paused && !state.cancelled {
                    state = control
                        .0
                        .changed
                        .wait(state)
                        .unwrap_or_else(|p| p.into_inner());
                }
                if state.cancelled {
                    break;
                }
                let next = lock(queue).pop_front();
                drop(state);
                let Some((index, item)) = next else {
                    break;
                };
                if sender.send(Message::Started(index)).is_err() {
                    control.cancel();
                    break;
                }
                let outcome = match catch_unwind(AssertUnwindSafe(|| work(item, control))) {
                    Ok(WorkOutcome::Success(value)) => JobResult::Success(value),
                    Ok(WorkOutcome::Failure(error)) => JobResult::Failure(error),
                    Ok(WorkOutcome::Fatal(error)) => {
                        control.cancel();
                        JobResult::Fatal(error)
                    }
                    Ok(WorkOutcome::Cancelled) => {
                        control.cancel();
                        JobResult::Cancelled
                    }
                    Err(_) => {
                        control.cancel();
                        JobResult::Panicked
                    }
                };
                if sender.send(Message::Finished(index, outcome)).is_err() {
                    control.cancel();
                    break;
                }
            });
        }
        drop(sender);
        for message in receiver {
            let next_event = match message {
                Message::Started(index) => BatchEvent::JobStarted { index },
                Message::Finished(index, result) => {
                    if observer_panic.is_none() {
                        observer_panic = catch_unwind(AssertUnwindSafe(|| {
                            observer(SchedulerNotice::Result {
                                index,
                                result: &result,
                            })
                        }))
                        .err();
                        if observer_panic.is_some() {
                            control.cancel();
                        }
                    }
                    results[index] = Some(result);
                    completed += 1;
                    BatchEvent::JobFinished {
                        index,
                        completed,
                        total,
                    }
                }
            };
            if observer_panic.is_none() {
                observer_panic = catch_unwind(AssertUnwindSafe(|| {
                    observer(SchedulerNotice::Progress(next_event))
                }))
                .err();
                if observer_panic.is_some() {
                    control.cancel();
                }
            }
        }
    });
    if let Some(panic) = observer_panic {
        resume_unwind(panic);
    }
    let cancelled = control.is_cancelled();
    observer(SchedulerNotice::Progress(BatchEvent::Finished {
        completed,
        total,
        cancelled,
    }));
    Ok(BatchResults {
        items: results,
        cancelled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn runs_with_bounded_concurrency_and_returns_input_order() {
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let mut events = Vec::new();
        let result = run(
            (0..24).collect(),
            3,
            &BatchControl::new(),
            |value, _| {
                let count = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(count, Ordering::SeqCst);
                thread::sleep(Duration::from_millis((24 - value) as u64));
                active.fetch_sub(1, Ordering::SeqCst);
                WorkOutcome::<_, ()>::Success(value * 2)
            },
            |event| events.push(event),
        )
        .unwrap();
        assert!(peak.load(Ordering::SeqCst) <= 3);
        for (index, item) in result.items.into_iter().enumerate() {
            assert_eq!(item, Some(JobResult::Success(index * 2)));
        }
        let progress: Vec<_> = events
            .iter()
            .filter_map(|e| {
                if let BatchEvent::JobFinished { completed, .. } = e {
                    Some(*completed)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(progress, (1..=24).collect::<Vec<_>>());
        assert_eq!(
            events.last(),
            Some(&BatchEvent::Finished {
                completed: 24,
                total: 24,
                cancelled: false
            })
        );
    }

    #[test]
    fn paused_batch_does_not_claim_until_resumed() {
        let control = BatchControl::new();
        control.set_paused(true);
        let active = Arc::new(AtomicUsize::new(0));
        let worker_control = control.clone();
        let seen = Arc::clone(&active);
        let handle = thread::spawn(move || {
            run(
                vec![1, 2],
                2,
                &worker_control,
                |n, _| {
                    seen.fetch_add(1, Ordering::SeqCst);
                    WorkOutcome::<_, ()>::Success(n)
                },
                |_| {},
            )
            .unwrap()
        });
        thread::sleep(Duration::from_millis(50));
        assert_eq!(active.load(Ordering::SeqCst), 0);
        control.set_paused(false);
        assert_eq!(handle.join().unwrap().items.len(), 2);
        assert_eq!(active.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn pause_after_active_finishes_prevents_next_claim() {
        let control = BatchControl::new();
        let worker_control = control.clone();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let handle = thread::spawn(move || {
            run(
                vec![0, 1],
                1,
                &worker_control,
                |n, _| {
                    started_tx.send(n).unwrap();
                    if n == 0 {
                        lock(&release_rx).recv().unwrap();
                    }
                    WorkOutcome::<_, ()>::Success(n)
                },
                |_| {},
            )
            .unwrap()
        });
        assert_eq!(started_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 0);
        control.set_paused(true);
        release_tx.send(()).unwrap();
        assert!(started_rx.recv_timeout(Duration::from_millis(100)).is_err());
        control.set_paused(false);
        assert_eq!(started_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        assert_eq!(handle.join().unwrap().items.len(), 2);
    }

    #[test]
    fn fatal_waits_for_another_active_job_to_clean_up() {
        let active = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&active);
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let result = run(
            vec![0, 1, 2],
            2,
            &BatchControl::new(),
            move |n, control| {
                seen.fetch_add(1, Ordering::SeqCst);
                barrier.wait();
                if n == 0 {
                    seen.fetch_sub(1, Ordering::SeqCst);
                    WorkOutcome::<(), _>::Fatal("checkpoint failed")
                } else {
                    while !control.is_cancelled() {
                        thread::yield_now();
                    }
                    thread::sleep(Duration::from_millis(10));
                    seen.fetch_sub(1, Ordering::SeqCst);
                    WorkOutcome::Cancelled
                }
            },
            |_| {},
        )
        .unwrap();
        assert!(result.cancelled);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert!(result.items[2].is_none());
    }

    #[test]
    fn cancel_wakes_paused_workers_and_keeps_pending_unstarted() {
        let control = BatchControl::new();
        control.set_paused(true);
        let copy = control.clone();
        let handle = thread::spawn(move || {
            run(
                vec![1, 2],
                2,
                &copy,
                |n, _| WorkOutcome::<_, ()>::Success(n),
                |_| {},
            )
            .unwrap()
        });
        control.cancel();
        let result = handle.join().unwrap();
        assert!(result.cancelled);
        assert!(result.items.iter().all(Option::is_none));
    }

    #[test]
    fn fatal_and_panic_stop_new_work_but_wait_for_running_work() {
        for panic_worker in [false, true] {
            let running = AtomicUsize::new(0);
            let result = run(
                (0..100).collect(),
                1,
                &BatchControl::new(),
                |_, _| {
                    running.fetch_add(1, Ordering::SeqCst);
                    if panic_worker {
                        panic!("worker panic");
                    }
                    WorkOutcome::<(), _>::Fatal("fatal")
                },
                |_| {},
            )
            .unwrap();
            assert!(result.cancelled);
            assert_eq!(running.load(Ordering::SeqCst), 1);
            assert!(result.items[1..].iter().all(Option::is_none));
        }
    }

    #[test]
    fn ordinary_file_failure_does_not_stop_other_items() {
        let result = run(
            vec![0, 1, 2],
            2,
            &BatchControl::new(),
            |n, _| {
                if n == 1 {
                    WorkOutcome::Failure("bad")
                } else {
                    WorkOutcome::Success(n)
                }
            },
            |_| {},
        )
        .unwrap();
        assert_eq!(
            result.items,
            vec![
                Some(JobResult::Success(0)),
                Some(JobResult::Failure("bad")),
                Some(JobResult::Success(2))
            ]
        );
        assert!(!result.cancelled);
    }

    #[test]
    fn observer_panic_cancels_and_waits_for_active_jobs() {
        let active = AtomicUsize::new(0);
        let result = catch_unwind(AssertUnwindSafe(|| {
            let _ = run(
                (0..10).collect(),
                2,
                &BatchControl::new(),
                |n, _| {
                    active.fetch_add(1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(15));
                    active.fetch_sub(1, Ordering::SeqCst);
                    WorkOutcome::<_, ()>::Success(n)
                },
                |event| {
                    if matches!(event, BatchEvent::JobStarted { .. }) {
                        panic!("observer panic");
                    }
                },
            );
        }));
        assert!(result.is_err());
        assert_eq!(active.load(Ordering::SeqCst), 0);
    }
    #[test]
    fn result_observer_panic_drains_active_workers() {
        let active = AtomicUsize::new(0);
        let result = catch_unwind(AssertUnwindSafe(|| {
            let _ = run_observed(
                (0..8).collect(),
                2,
                &BatchControl::new(),
                |n, _| {
                    active.fetch_add(1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(15));
                    active.fetch_sub(1, Ordering::SeqCst);
                    WorkOutcome::<_, ()>::Success(n)
                },
                |notice| {
                    if matches!(notice, SchedulerNotice::Result { .. }) {
                        panic!("observer panic");
                    }
                },
            );
        }));
        assert!(result.is_err());
        assert_eq!(active.load(Ordering::SeqCst), 0);
    }
}
