//! Only live batch capabilities with a synced, sealed plan enter the retry
//! rounds. No journal or saved review entry can start an automatic action.
use super::{prepare_subfolder, record, DeferredOriginalAction, Outcome};
use crate::{
    batch_coordinator::BatchCoordinator,
    original_action_retry::{RetryIntent, RetryReceipt},
    original_eligibility::assess_protected_move,
    original_move_coordinator::{MoveNotice, MoveRuntime},
    original_retry_store,
    output_commit::{journal_io::LockedDirectory, CommitReceipt},
};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    time::{Duration, Instant},
};

pub(crate) enum Job {
    Verified(DeferredOriginalAction),
    Protected {
        file_id: String,
        receipt: CommitReceipt,
        destination: PathBuf,
    },
}

impl From<DeferredOriginalAction> for Job {
    fn from(job: DeferredOriginalAction) -> Self {
        Self::Verified(job)
    }
}

impl Job {
    fn id(&self) -> &str {
        match self {
            Self::Verified(job) => &job.file_id,
            Self::Protected { file_id, .. } => file_id,
        }
    }

    fn receipt(&self) -> &CommitReceipt {
        match self {
            Self::Verified(job) => job.receipt.commit(),
            Self::Protected { receipt, .. } => receipt,
        }
    }

    fn intent(&self) -> RetryIntent {
        let destination = match self {
            Self::Verified(job) if job.delete => return RetryIntent::Delete,
            Self::Verified(job) => &job.destination,
            Self::Protected { destination, .. } => destination,
        };
        RetryIntent::Move {
            destination: destination.clone(),
            prepare_subfolder: true,
        }
    }

    fn keep_if_not_smaller(&self) -> bool {
        matches!(self, Self::Verified(job) if job.keep_if_not_smaller)
    }

    fn plan(&self, journal: &LockedDirectory, root: &Path) -> io::Result<Option<String>> {
        let (summary, verification) = match self {
            Self::Verified(job) => {
                let id = uuid::Uuid::new_v4().to_string();
                record(journal, root, &id, "pending", job)?;
                (Some(id), Some(job.receipt.verification()))
            }
            Self::Protected { .. } => (None, None),
        };
        original_retry_store::plan(
            self.id(),
            self.receipt(),
            verification,
            &self.intent(),
            self.keep_if_not_smaller(),
        )?;
        Ok(summary)
    }

    fn retain(self, coordinator: &BatchCoordinator) -> io::Result<()> {
        let intent = self.intent();
        let keep = self.keep_if_not_smaller();
        let (id, receipt) = match self {
            Self::Verified(job) => (job.file_id, RetryReceipt::Verified(job.receipt)),
            Self::Protected {
                file_id, receipt, ..
            } => (file_id, RetryReceipt::Published(receipt)),
        };
        coordinator
            .review_receipts()
            .insert_retry(id, receipt, intent, keep)
    }

    fn attempt(
        &self,
        runtime: &MoveRuntime,
        cancel: &AtomicBool,
        notice: &Sender<MoveNotice>,
    ) -> io::Result<Outcome> {
        if cancel.load(Ordering::Acquire) {
            return Ok(Outcome::Review(
                "Cancelled; pending action requires review".into(),
            ));
        }
        let receipt = self.receipt();
        if receipt.mutation_possible.load(Ordering::Acquire) {
            return Ok(Outcome::Review(
                "Original action may have completed. Check the original and destination folders.".into(),
            ));
        }
        let destination = match self {
            Self::Verified(job) if !job.enabled => return Ok(Outcome::Kept),
            // Delete errors are terminal outcomes, never retry candidates.
            Self::Verified(job) if job.delete => {
                return Ok(tauri::async_runtime::block_on(
                    job.run(runtime, cancel, notice),
                ))
            }
            Self::Verified(job) => &job.destination,
            Self::Protected { destination, .. } => destination,
        };
        #[cfg(test)]
        tests::before_move()?;
        attempt_move(
            self.id(),
            receipt,
            destination,
            self.keep_if_not_smaller(),
            runtime,
            cancel,
            notice,
        )
    }
}

pub(super) fn transient(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(32 | 33)) || error.kind() == io::ErrorKind::WouldBlock
}

pub(super) fn attempt_move(
    file_id: &str,
    receipt: &CommitReceipt,
    destination: &Path,
    keep: bool,
    runtime: &MoveRuntime,
    cancel: &AtomicBool,
    notice: &Sender<MoveNotice>,
) -> io::Result<Outcome> {
    let Some(eligibility) = assess_protected_move(receipt, destination, keep, cancel)? else {
        return Ok(Outcome::Kept);
    };
    let _folders = prepare_subfolder(receipt.source_path(), destination)?;
    if destination.try_exists()? {
        return Ok(Outcome::Review("Original destination already exists; no file was overwritten. Resolve the collision, then retry this action.".into()));
    }
    tauri::async_runtime::block_on(runtime.move_queued(
        file_id,
        receipt,
        eligibility,
        destination,
        cancel,
        notice,
    ))?;
    Ok(Outcome::Moved)
}

fn write_summary(
    journal: &LockedDirectory,
    root: &Path,
    id: &str,
    outcome: &Outcome,
) -> io::Result<()> {
    let phase = match outcome {
        Outcome::Moved => "moved",
        Outcome::Deleted => "deleted",
        Outcome::Kept => "kept",
        Outcome::Review(_) => "review",
    };
    let mut file = journal.create_new(&root.join(format!("deferred-move-{id}-{phase}.json")))?;
    let value = serde_json::json!({"version":1,"id":id,"phase":phase,"recovery":"review-only"});
    file.write_all(&serde_json::to_vec(&value).map_err(io::Error::other)?)?;
    file.sync_all()
}

fn wait_round(delay: Duration, cancel: &AtomicBool) {
    let until = Instant::now() + delay;
    while !cancel.load(Ordering::Acquire) {
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(25)));
    }
}

// One backoff per round across the entire batch, at most 27.75 seconds of sleep.
// Every attempt releases its pins, thumbnail guards and catalog lease before
// the next file. A crash mid-round leaves only a review-only plan.
const BACKOFF_MS: &[u64] = &[250, 500, 1000, 2000, 4000, 8000, 12000];

pub(crate) fn run_post_conversion(
    coordinator: &BatchCoordinator,
    runtime: &MoveRuntime,
    root: &Path,
    jobs: Vec<impl Into<Job>>,
    cancel: &AtomicBool,
    notice: &Sender<MoveNotice>,
    mut report: impl FnMut(&str, Outcome),
) -> io::Result<()> {
    Queue {
        coordinator,
        runtime,
        root,
        cancel,
        notice,
        report: &mut report,
    }
    .run(jobs, BACKOFF_MS)
}

struct Queue<'a> {
    coordinator: &'a BatchCoordinator,
    runtime: &'a MoveRuntime,
    root: &'a Path,
    cancel: &'a AtomicBool,
    notice: &'a Sender<MoveNotice>,
    report: &'a mut dyn FnMut(&str, Outcome),
}

struct Pending {
    job: Job,
    summary: Option<String>,
}

impl Queue<'_> {
    fn attempt(
        &mut self,
        journal: &LockedDirectory,
        pending: Pending,
        last: bool,
        batch: u64,
    ) -> io::Result<Option<Pending>> {
        let Pending { job, summary } = pending;
        let mut exhausted = None;
        let mut outcome = match job.attempt(self.runtime, self.cancel, self.notice) {
            Ok(outcome) => outcome,
            Err(error)
                if !job.receipt().mutation_possible.load(Ordering::Acquire)
                    // A sync provider may briefly deny access. Only retry the
                    // native error in these bounded rounds, never a policy
                    // denial or an indefinite background retry for a bad ACL.
                    && (transient(&error) || error.raw_os_error() == Some(5)) =>
            {
                if self.cancel.load(Ordering::Acquire) {
                    Outcome::Review("Cancelled; pending move requires review".into())
                } else if last && error.raw_os_error() == Some(5) {
                    Outcome::Review(format!("Access denied after automatic retries. Original left in place. Check file and folder permissions, then retry the move. {error}"))
                } else if last {
                    let reason = if error.kind() == io::ErrorKind::WouldBlock {
                        "Still busy or changing"
                    } else {
                        "Still locked"
                    };
                    exhausted = Some(reason);
                    Outcome::Review(format!("{reason} after automatic retries. Original left in place. Retry the move when the file is free. {error}"))
                } else {
                    return Ok(Some(Pending { job, summary }));
                }
            }
            Err(error) => Outcome::Review(error.to_string()),
        };
        let id = job.id().to_owned();
        let retry = matches!(outcome, Outcome::Review(_)) && !self.cancel.load(Ordering::Acquire);
        if !matches!(outcome, Outcome::Review(_)) {
            let _ = original_retry_store::close_plan(job.receipt());
        }
        if let Some(key) = summary {
            if let Err(error) = write_summary(journal, self.root, &key, &outcome) {
                exhausted = None;
                outcome = Outcome::Review(format!(
                    "Action status could not be saved; inspect pending records: {error}"
                ));
            }
        }
        if retry {
            job.retain(self.coordinator)?;
            if let Some(reason) = exhausted.filter(|_| !self.cancel.load(Ordering::Acquire)) {
                let entry = self.coordinator.review_receipts().get_retry(&id)?;
                if self.coordinator.background.stage(batch, &id, entry) {
                    outcome = Outcome::Review(format!("{reason}. Original left in place. Background retries continue during this session, up to 10 minutes apart. Removing the file or clearing the queue stops retries."));
                }
            }
        }
        (self.report)(&id, outcome);
        Ok(None)
    }

    fn run(&mut self, jobs: Vec<impl Into<Job>>, delays: &[u64]) -> io::Result<()> {
        let Self {
            coordinator,
            runtime,
            root,
            cancel,
            ..
        } = *self;
        if !runtime.uses_coordinator(coordinator) || jobs.len() > 10000 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid automatic move phase",
            ));
        }
        let journal = LockedDirectory::open(root)?;
        let batch = coordinator.enter_post_conversion()?;
        let mut pending = Vec::new();
        for job in jobs {
            let job = job.into();
            let summary = match job.plan(&journal, root) {
                Ok(summary) => summary,
                Err(error) => {
                    let id = job.id().to_owned();
                    if !cancel.load(Ordering::Acquire) {
                        job.retain(coordinator)?;
                    }
                    // Plan failures are never sent through the retry rounds.
                    (self.report)(
                        &id,
                        Outcome::Review(format!("Could not record pending action: {error}")),
                    );
                    continue;
                }
            };
            if let Some(item) =
                self.attempt(&journal, Pending { job, summary }, delays.is_empty(), batch)?
            {
                pending.push(item);
            }
        }
        for (index, &ms) in delays.iter().enumerate() {
            if pending.is_empty() {
                break;
            }
            wait_round(Duration::from_millis(ms), cancel);
            for item in std::mem::take(&mut pending) {
                if let Some(item) =
                    self.attempt(&journal, item, index + 1 == delays.len(), batch)?
                {
                    pending.push(item);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
