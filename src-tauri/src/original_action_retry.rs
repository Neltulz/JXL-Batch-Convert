//! Session-only retry capabilities. Journals and renderer paths never create one.
//! Failed attempts retain the original policy; every attempt obtains fresh pins.
use crate::{
    original_move_coordinator::{MoveNotice, MoveRuntime},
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
    pub receipt: RetryReceipt,
    pub intent: RetryIntent,
    pub keep_if_not_smaller: bool,
}
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryReview {
    pub id: String,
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
    pub retry_action: Option<&'static str>,
}

#[cfg(test)]
#[path = "original_action_retry_tests.rs"]
mod tests;
impl RetryEntry {
    /// A session capability may repair a catalog entry invalidated by a failed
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
            return if path == receipt.source_path() {
                Ok(())
            } else {
                Err(io::Error::other("Original source path changed"))
            };
        }
        let parent = receipt
            .source_path()
            .parent()
            .ok_or_else(|| io::Error::other("Source folder unavailable"))?;
        let _pins = crate::original_eligibility::assess_protected_move(
            receipt,
            parent,
            self.keep_if_not_smaller,
            cancel,
        )?
        .ok_or_else(|| io::Error::other("Original retained by size policy"))?;
        catalog
            .restore_retry_original(id, receipt.source_path(), receipt.source_identity(), cancel)
            .map_err(io::Error::other)
    }
    pub fn review(&self, id: &str) -> RetryReview {
        let receipt = self.receipt.commit();
        RetryReview {
            id: id.into(), file_id: id.into(), source_path: receipt.source_path().to_owned(),
            output_path: receipt.destination.clone(),
            destination_path: match &self.intent { RetryIntent::Move { destination, .. } => Some(destination.clone()), _ => None },
            staging_path: None, status: "blocked", reasons: vec![],
            message: format!("The original {} failed. Retry checks the same source and published JXL again without converting.", self.intent.action()),
            retry_action: Some(self.intent.action()),
        }
    }
    pub fn validate_intent(&self) -> io::Result<()> {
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
                let eligibility = original_eligibility::assess_protected_move(
                    receipt,
                    destination,
                    self.keep_if_not_smaller,
                    cancel,
                )?
                .ok_or_else(|| io::Error::other("Original retained by size policy"))?;
                let _folders = if *prepare_subfolder {
                    Some(crate::original_auto_move::prepare_subfolder(
                        receipt.source_path(),
                        destination,
                    )?)
                } else {
                    None
                };
                // Preserve collisions and avoid invalidating an unchanged catalog entry.
                if destination.try_exists()? {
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
        review.message = format!(
            "Original {} completed after fresh source and JXL verification.",
            self.intent.action()
        );
        Ok(review)
    }
}
