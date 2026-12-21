//! Only the live automatic queue can schedule work. Disk evidence can veto a
//! move, never schedule one. A single drained event worker services all batches.
use super::queue::{attempt_move, transient};
use crate::{
    batch_coordinator::BatchCoordinator,
    original_action_retry::{RetryEntry, RetryIntent, RetryReview},
    original_move_coordinator::{MoveNotice, MoveRuntime},
    original_retry_store as store,
};
use std::{
    collections::{HashMap, HashSet},
    io,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

// A sync client may hold a file for hours. Repeat the final interval until
// cancellation or session exit, without growing the counter or keeping pins.
const DELAYS: &[u64] = &[15, 30, 60, 120, 300, 600];

struct Pending {
    batch: u64,
    entry: Arc<RetryEntry>,
    cancel: AtomicBool,
    executing: Mutex<()>,
}

struct Scheduled {
    work: Arc<Pending>,
    due: Option<Instant>,
    round: usize,
}

#[derive(Default)]
struct State {
    files: HashMap<String, Scheduled>,
    running: bool,
}

#[derive(Default)]
pub(crate) struct BackgroundMoves {
    state: Mutex<State>,
    wake: Condvar,
}

impl BackgroundMoves {
    // Called under the coordinator gate so no new batch can stage a move.
    pub(crate) fn is_idle(&self) -> bool {
        self.state.try_lock().is_ok_and(|state| state.files.is_empty() && !state.running)
    }

    pub(super) fn stage(&self, batch: u64, id: &str, entry: Arc<RetryEntry>) -> bool {
        if !entry.durable
            || entry.validate_intent().is_err()
            || !matches!(
                entry.intent,
                RetryIntent::Move {
                    prepare_subfolder: true,
                    ..
                }
            )
        {
            return false;
        }
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if state.files.len() >= 10000 || state.files.contains_key(id) {
            return false;
        }
        state.files.insert(
            id.into(),
            Scheduled {
                work: Arc::new(Pending {
                    batch,
                    entry,
                    cancel: AtomicBool::new(false),
                    executing: Mutex::new(()),
                }),
                due: None,
                round: 0,
            },
        );
        true
    }

    pub(crate) fn cancel(&self, ids: Option<&[String]>) -> Result<(), String> {
        let ids = ids.map(|v| v.iter().collect::<HashSet<_>>());
        let mut state = self.state.lock().map_err(|_| "Move queue unavailable.")?;
        let mut stopped = vec![];
        for (id, item) in &state.files {
            if ids.as_ref().is_none_or(|set| set.contains(id)) {
                item.work.cancel.store(true, Ordering::Release);
                stopped.push(item.work.clone());
            }
        }
        // The worker releases executing before locking state. Keep cancelled
        // items visible until the last possible rename has returned.
        for work in stopped {
            drop(work.executing.lock().unwrap_or_else(|e| e.into_inner()));
        }
        state
            .files
            .retain(|_, item| !item.work.cancel.load(Ordering::Acquire));
        self.wake.notify_one();
        Ok(())
    }

    /// Only arm on confirmed completion and drain. Concurrent batches can
    /// append to a sleeping worker without starting another one.
    pub(crate) fn finish_batch(&self, batch: u64, success: bool) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        let due = Instant::now() + Duration::from_secs(DELAYS[0]);
        state.files.retain(|_, item| {
            if item.work.batch != batch {
                return true;
            }
            item.due = Some(due);
            success
        });
        self.wake.notify_one();
        if state.running || state.files.values().all(|item| item.due.is_none()) {
            return false;
        }
        state.running = true;
        true
    }

    #[cfg(test)]
    pub(super) fn expedite(&self) {
        let mut state = self.state.lock().unwrap();
        for item in state.files.values_mut().filter(|item| item.due.is_some()) {
            item.due = Some(Instant::now());
        }
        self.wake.notify_one();
    }

    #[cfg(test)]
    pub(super) fn wait_for_retry(&self, id: &str) -> Duration {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            {
                let state = self.state.lock().unwrap();
                let item = state.files.get(id).expect("move stopped while locked");
                if item.due.is_some_and(|due| due > Instant::now()) {
                    return Duration::from_secs(DELAYS[item.round]);
                }
            }
            assert!(Instant::now() < deadline, "move was not rescheduled");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(crate) fn run(
        &self,
        worker: Worker,
        trusted: impl Fn() -> bool,
        mut notify: impl FnMut(u64, Update),
    ) {
        loop {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            let Some(next) = state.files.values().filter_map(|v| v.due).min() else {
                state.running = false;
                return;
            };
            let now = Instant::now();
            if next > now {
                drop(self.wake.wait_timeout(state, next - now));
                continue;
            }
            let ready: Vec<_> = state
                .files
                .iter()
                .filter(|(_, v)| v.due.is_some_and(|d| d <= now))
                .map(|(id, v)| (id.clone(), v.work.clone()))
                .collect();
            drop(state);
            for (id, work) in ready {
                let authorized = trusted();
                let result = {
                    let Ok(_guard) = work.executing.lock() else {
                        return;
                    };
                    if work.cancel.load(Ordering::Acquire) {
                        continue;
                    }
                    if !authorized {
                        Attempt::Stop
                    } else {
                        worker.attempt(&id, &work, |update| {
                            notify(work.batch, update)
                        })
                    }
                };
                let Ok(mut state) = self.state.lock() else {
                    return;
                };
                let Some(item) = state.files.get_mut(&id) else {
                    continue;
                };
                if !Arc::ptr_eq(&work, &item.work) {
                    continue;
                }
                match result {
                    Attempt::Stop => {
                        state.files.remove(&id);
                    }
                    Attempt::Busy => item.due = Some(Instant::now() + Duration::from_secs(5)),
                    Attempt::Retry => {
                        item.round = (item.round + 1).min(DELAYS.len() - 1);
                        item.due = Some(Instant::now() + Duration::from_secs(DELAYS[item.round]));
                    }
                }
            }
        }
    }
}

pub(crate) enum Update {
    Notice(MoveNotice),
    Result(RetryReview),
}
enum Attempt {
    Busy,
    Retry,
    Stop,
}

pub(crate) struct Worker<'a> {
    pub coordinator: &'a BatchCoordinator,
    pub runtime: &'a MoveRuntime,
    pub journal: &'a Path,
    pub decoder: &'a Path,
}
impl Worker<'_> {
    fn attempt(
        &self,
        id: &str,
        work: &Pending,
        mut notify: impl FnMut(Update),
    ) -> Attempt {
        let Some(root) = self.journal.parent() else {
            return Attempt::Stop;
        };
        let _lease = match crate::admission_lease::acquire(root) {
            Ok(v) => v,
            Err(e) if transient(&e) => return Attempt::Busy,
            Err(error) => {
                eprintln!("[JXL] Background move stopped at admission: {error}");
                return Attempt::Stop;
            }
        };
        match self.coordinator.lock_for_original_action() {
            Ok(gate) => drop(gate),
            Err(e) if transient(&e) => return Attempt::Busy,
            Err(error) => {
                eprintln!("[JXL] Background move could not acquire the batch gate: {error}");
                return Attempt::Stop;
            }
        }
        let entry = &work.entry;
        let receipt = entry.receipt.commit();
        let RetryIntent::Move {
            destination,
            prepare_subfolder: true,
        } = &entry.intent
        else {
            return Attempt::Stop;
        };
        // A confirmed manual retry may already have consumed this evidence.
        // Do not replace its result with an obsolete failure notification.
        let Ok(key) = store::id(receipt) else {
            return Attempt::Stop;
        };
        let saved = match store::load(self.journal, key, self.decoder) {
            Ok(saved) => saved,
            Err(error) if transient(&error) => return Attempt::Retry,
            Err(_) => {
                if matches!(store::still_pending(self.journal, key), Ok(true))
                    && !work.cancel.load(Ordering::Acquire)
                {
                    let mut review = entry.review(id);
                    review.retry_action = None;
                    review.message = "Background move stopped because the saved verification record could not be checked. Check the original and destination folders.".into();
                    notify(Update::Result(review));
                }
                return Attempt::Stop;
            }
        };
        let mut review = entry.review(id);
        let (tx, rx) = mpsc::channel();
        let result = (|| -> io::Result<()> {
            entry.validate_intent()?;
            if saved.file_id() != id
                || !matches!(&saved.entry.intent, RetryIntent::Move {destination: d, prepare_subfolder: true} if d == destination)
            {
                return Err(io::Error::other("Move evidence changed"));
            }
            let claim = saved.claim(self.journal)?;
            let result = attempt_move(
                id,
                receipt,
                destination,
                entry.keep_if_not_smaller,
                self.runtime,
                &work.cancel,
                &tx,
            );
            let moved = matches!(result, Ok(super::Outcome::Moved));
            if moved {
                review.status = "moved";
                review.retry_action = None;
                review.retry_storage = None;
                review.message = "Original moved after background verification.".into();
                if store::save_outcome(self.journal, id, receipt, &review).is_err() {
                    review
                        .message
                        .push_str(" Could not save the result; check the original and destination folders.");
                }
            }
            if claim.finish(moved, receipt).is_err() {
                return Err(io::Error::other(
                    "Move status could not be saved; check the original and destination folders.",
                ));
            }
            match result? {
                super::Outcome::Moved => Ok(()),
                super::Outcome::Review(reason) => Err(io::Error::other(reason)),
                _ => Err(io::Error::other("Original retained by policy.")),
            }
        })();
        for notice in rx.try_iter() {
            notify(Update::Notice(notice));
        }
        let uncertain = receipt.mutation_possible.load(Ordering::Acquire);
        if uncertain || review.status == "moved" {
            let _ = self.coordinator.review_receipts().finish_retry(id, entry);
        }
        if let Err(error) = result {
            if !uncertain && transient(&error) {
                return Attempt::Retry;
            }
            if review.status == "moved" {
                review
                    .message
                    .push_str(" Check the original and destination folders for the saved status.");
            } else if uncertain {
                review.status = "uncertain";
                review.retry_action = None;
                review.retry_storage = None;
                review.message =
                    "Move may have completed. Check both the original and destination folders before taking further action.".into();
            } else {
                review.message = format!("Automatic move retry stopped. Check the original and destination folders. {error}");
            }
        }
        if !work.cancel.load(Ordering::Acquire) || uncertain {
            notify(Update::Result(review));
        }
        Attempt::Stop
    }
}
