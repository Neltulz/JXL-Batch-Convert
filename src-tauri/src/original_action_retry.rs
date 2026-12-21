//! Original action retry. Only session receipts or authenticated failures can enter.
//! Failed attempts retain the original policy; every attempt obtains fresh pins.
use crate::{
    original_move_coordinator::{wait_for_access, MoveNotice, MoveRuntime},
    original_move_transaction::LockWait,
    original_protection_evidence::AutomaticReceipt,
    original_review_receipts::ReviewReceipt,
    output_commit::CommitReceipt,
};
use std::{
    io,
    path::PathBuf,
    sync::{atomic::AtomicBool, mpsc::Sender, Arc},
};

pub enum RetryReceipt {
    Verified(AutomaticReceipt),
    Published(CommitReceipt),
    Reviewed(Arc<ReviewReceipt>),
}
impl RetryReceipt {
    pub fn commit(&self) -> &CommitReceipt {
        match self {
            Self::Verified(value) => value.commit(),
            Self::Published(value) => value,
            Self::Reviewed(value) => &value.receipt,
        }
    }
}
#[derive(Clone, Debug)]
pub enum RetryIntent {
    Move {
        destination: PathBuf,
        prepare_subfolder: bool,
    },
    Delete,
    Recycle {
        decoder: PathBuf,
    },
}
impl RetryIntent {
    pub fn action(&self) -> &'static str {
        match self {
            Self::Move { .. } => "move",
            Self::Delete => "delete",
            Self::Recycle { .. } => "recycle",
        }
    }
}
pub struct RetryEntry {
    pub durable: bool,
    pub receipt: RetryReceipt,
    pub intent: RetryIntent,
    pub keep_if_not_smaller: bool,
}
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryReview {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publication_id: Option<String>,
    pub file_id: String,
    pub source_path: PathBuf,
    pub output_path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staging_path: Option<PathBuf>,
    pub status: &'static str,
    pub reasons: Vec<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_storage: Option<&'static str>,
    pub keep_if_not_smaller: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_action: Option<&'static str>,
}

#[cfg(test)]
#[path = "original_action_retry_tests.rs"]
mod tests;
impl RetryReview {
    pub fn unavailable(id: &str) -> Self {
        let message = "Saved original action could not be verified. Check the original and output folders; retry is unavailable.";
        Self {
            id: id.into(),
            publication_id: None,
            file_id: String::new(),
            source_path: PathBuf::new(),
            output_path: PathBuf::new(),
            destination_path: None,
            staging_path: None,
            status: "blocked",
            reasons: vec![],
            message: message.into(),
            retry_storage: Some("restored"),
            keep_if_not_smaller: false,
            retry_action: None,
        }
    }
}
impl RetryEntry {
    fn pin_files(
        &self,
        cancel: &AtomicBool,
    ) -> io::Result<crate::original_eligibility::Eligibility> {
        let receipt = self.receipt.commit();
        let parent = receipt
            .source_path()
            .parent()
            .ok_or_else(|| io::Error::other("Source folder unavailable"))?;
        use crate::original_eligibility::{assess_protected_move, assess_strict_retry};
        match &self.intent {
            RetryIntent::Move { destination, .. } => {
                assess_protected_move(receipt, destination, false, cancel)
            }
            RetryIntent::Delete | RetryIntent::Recycle { .. } => {
                assess_strict_retry(receipt, parent, self.keep_if_not_smaller, cancel)
            }
        }?
        .ok_or_else(|| io::Error::other("Original retained by size policy"))
    }
    // Authorization and catalog restoration run on a blocking worker before the move runtime.
    fn pin_for_retry(&self, cancel: &AtomicBool) -> io::Result<crate::original_eligibility::Eligibility> {
        if matches!(self.intent, RetryIntent::Move { .. }) {
            return LockWait::default().retry(cancel, || self.pin_files(cancel));
        }
        self.pin_files(cancel)
    }
    pub fn check_files(&self, cancel: &AtomicBool) -> io::Result<()> {
        self.pin_for_retry(cancel).map(drop)
    }
    pub fn check_review(&self, review: &mut RetryReview, cancel: &AtomicBool) {
        // Inventory must not wait ten seconds per locked file. A sharing violation
        // can be retried, but execution still requires every identity check.
        if let Err(error) = self.pin_files(cancel) {
            if matches!(self.intent, RetryIntent::Move { .. })
                && LockWait::default().delay(&error).is_some()
            {
                review.message = "The original or JXL is in use. Retry move will wait briefly for access and verify both files before moving.".into();
                return;
            }
            review.retry_action = None;
            review.message = format!(
                "Original {} needs review. Check the original and published JXL. {error}",
                self.intent.action()
            );
        }
    }
    /// A verified retry may repair a catalog entry invalidated by a failed
    /// action, but only while the exact original and JXL still pass fresh checks.
    /// A staged/missing/replaced source never passes this path.
    pub fn restore_catalog(
        &self,
        id: &str,
        catalog: &crate::drop_intake::DropState,
        cancel: &AtomicBool,
    ) -> io::Result<()> {
        let receipt = self.receipt.commit();
        if let Ok(path) = catalog.resolve_id(id) {
            // Intake canonicalizes Windows paths (including the verbatim prefix).
            // Compare the exact resolved names, never just file IDs or basenames.
            // The move still verifies both snapshots and the catalog identity.
            return if path == receipt.source_path()
                || std::fs::canonicalize(&path)? == std::fs::canonicalize(receipt.source_path())?
            {
                Ok(())
            } else {
                Err(io::Error::other("Original source path changed"))
            };
        }
        // Keep the authenticated conversion identity intact. A sync client may
        // have updated ChangeTime before this MOVE, so restore the exact source
        // currently held by the read pin. Removal pins still require equality.
        let pins = self.pin_for_retry(cancel)?;
        catalog
            .restore_retry_original(id, receipt.source_path(), pins.source_identity(), cancel)
            .map_err(io::Error::other)
    }
    pub fn review(&self, id: &str) -> RetryReview {
        let receipt = self.receipt.commit();
        let message = format!(
            "The original {} failed. Retry checks the same source and published JXL again without converting.",
            self.intent.action()
        );
        RetryReview {
            id: id.into(),
            publication_id: crate::original_retry_store::id(receipt).ok().map(str::to_owned),
            file_id: id.into(),
            source_path: receipt.source_path().to_owned(),
            output_path: receipt.destination.clone(),
            destination_path: match &self.intent {
                RetryIntent::Move { destination, .. } => Some(destination.clone()),
                _ => None,
            },
            staging_path: None,
            status: "blocked",
            reasons: vec![],
            message,
            retry_storage: Some("session"),
            keep_if_not_smaller: self.keep_if_not_smaller && !matches!(self.intent, RetryIntent::Move { .. }),
            retry_action: Some(self.intent.action()),
        }
    }
    pub fn validate_intent(&self) -> io::Result<()> {
        if self
            .receipt
            .commit()
            .mutation_possible
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(io::Error::other(
                "Original action may have completed. Check the original and destination folders before taking further action.",
            ));
        }
        match (&self.receipt, &self.intent) {
            (RetryReceipt::Verified(_), _) | (_, RetryIntent::Move { .. }) => Ok(()),
            _ => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Removal requires preservation evidence",
            )),
        }
    }
    pub async fn execute(
        &self,
        id: &str,
        runtime: &MoveRuntime,
        cancel: &AtomicBool,
        notices: &Sender<MoveNotice>,
    ) -> io::Result<RetryReview> {
        use crate::original_eligibility;
        self.validate_intent()?;
        let receipt = self.receipt.commit();
        let mut review = self.review(id);
        match &self.intent {
            RetryIntent::Move {
                destination,
                prepare_subfolder,
            } => {
                let mut wait = LockWait::default();
                let eligibility = wait_for_access(&mut wait, cancel, || {
                    original_eligibility::assess_protected_move(receipt, destination, false, cancel)
                })
                .await?
                .ok_or_else(|| io::Error::other("Original retained by size policy"))?;
                let _folders = if *prepare_subfolder {
                    Some(wait_for_access(&mut wait, cancel, || {
                        crate::original_auto_move::prepare_subfolder(receipt.source_path(), destination)
                    }).await?)
                } else {
                    None
                };
                // Preserve collisions and avoid invalidating an unchanged catalog entry.
                if wait_for_access(&mut wait, cancel, || destination.try_exists()).await? {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "Destination exists; move retained for retry. No file was overwritten.",
                    ));
                }
                runtime
                    .move_original(id, receipt, eligibility, destination, cancel, notices)
                    .await?;
                review.status = "moved";
            }
            RetryIntent::Delete => {
                let RetryReceipt::Verified(verified) = &self.receipt else {
                    unreachable!()
                };
                let parent = receipt
                    .source_path()
                    .parent()
                    .ok_or_else(|| io::Error::other("Source folder unavailable"))?;
                let eligibility = original_eligibility::assess_automatic_verified_delete(
                    verified,
                    parent,
                    true,
                    self.keep_if_not_smaller,
                    cancel,
                )?
                .ok_or_else(|| io::Error::other("Original retained by size policy"))?;
                runtime
                    .delete_original(id, receipt, eligibility, cancel, notices)
                    .await?;
                review.status = "deleted";
            }
            RetryIntent::Recycle { decoder } => {
                let RetryReceipt::Verified(verified) = &self.receipt else {
                    unreachable!()
                };
                review.staging_path = Some(
                    runtime
                        .recycle_verified(
                            id,
                            verified,
                            decoder,
                            self.keep_if_not_smaller,
                            cancel,
                            notices,
                        )
                        .await?
                        .ok_or_else(|| io::Error::other("Original retained by size policy"))?,
                );
                review.status = "recycled";
            }
        }
        review.retry_action = None;
        review.retry_storage = None;
        review.message = format!(
            "Original {} completed after fresh source and JXL verification.",
            self.intent.action()
        );
        Ok(review)
    }
}
