//! Explicit, confirmed retry with the same admission and provenance gates as a batch.
use crate::{
    batch_coordinator::BatchCoordinator,
    drop_intake::DropState,
    original_action_retry::{RetryEntry, RetryIntent, RetryReceipt, RetryReview},
    original_move_coordinator::{MoveNotice, MoveRuntime},
    original_retry_store::{self as store, Saved},
    original_review_receipts::ReceiptRegistry,
};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
};

enum Candidate {
    Saved(Box<Saved>),
    Session(Arc<RetryEntry>),
}
impl Candidate {
    fn resolve(
        id: &str,
        registry: &ReceiptRegistry,
        journal: &Path,
        decoder: &Path,
    ) -> Result<Self, String> {
        if let Ok(entry) = registry.get_retry(id) {
            if !entry.durable {
                return Ok(Self::Session(entry));
            }
        }
        store::load(journal, id, decoder)
            .map(|v| Self::Saved(Box::new(v)))
            .map_err(|_| "Retry expired or unverifiable. Refresh recovery records.".into())
    }
    fn entry(&self) -> &RetryEntry {
        match self {
            Self::Saved(s) => &s.entry,
            Self::Session(s) => s,
        }
    }
    fn file_id<'a>(&'a self, id: &'a str) -> &'a str {
        match self {
            Self::Saved(s) => s.file_id(),
            Self::Session(_) => id,
        }
    }
    fn claim(
        &self,
        id: &str,
        registry: &ReceiptRegistry,
        journal: &Path,
    ) -> Result<Option<store::Claim>, String> {
        match self {
            Self::Saved(s) => s.claim(journal).map(Some).map_err(|_| {
                "Saved retry changed or was already attempted. Refresh recovery records.".into()
            }),
            Self::Session(expected) => {
                if !registry
                    .get_retry(id)
                    .is_ok_and(|v| Arc::ptr_eq(expected, &v))
                {
                    return Err("Session retry expired.".into());
                }
                Ok(None)
            }
        }
    }
}
pub(crate) struct RetryService<'a> {
    pub coordinator: &'a BatchCoordinator,
    pub catalog: &'a DropState,
    pub runtime: &'a MoveRuntime,
    pub journal: &'a Path,
    pub decoder: &'a Path,
}
impl RetryService<'_> {
    pub fn run(
        &self,
        id: &str,
        confirm: impl FnOnce(&RetryReview) -> bool,
        mut notify: impl FnMut(MoveNotice),
    ) -> Result<RetryReview, String> {
        let Self {
            coordinator,
            catalog,
            runtime,
            journal,
            decoder,
        } = *self;
        let registry = coordinator.review_receipts();
        let root = journal
            .parent()
            .ok_or("Recovery history directory unavailable.")?;
        let candidate = Candidate::resolve(id, &registry, journal, decoder)?;
        let expected = candidate.entry();
        let review = expected.review(id);
        if !confirm(&review) {
            return Err("Original action cancelled. Retry remains available.".into());
        }
        let _admission = crate::admission_lease::acquire(root)
            .map_err(|_| "Another batch, recovery or original action is active.")?;
        {
            let _idle = coordinator
                .lock_for_original_action()
                .map_err(|e| e.to_string())?;
        }
        crate::unresolved_output_gate::check(root, journal).map_err(|e| e.to_string())?;
        let (_lease, history, fresh) = crate::recovered_registry::acquire_batch_lease(root)
            .map_err(|_| "Recovered-file history unavailable. Original retained.")?;
        let receipt = expected.receipt.commit();
        let identity = receipt.source_identity();
        if !fresh || history.contains_key(&(identity.device.clone(), identity.inode.clone())) {
            return Err("Recovered originals require review. Original retained.".into());
        }
        let cancel = AtomicBool::new(false);
        let candidate = match candidate {
            Candidate::Saved(saved) => Candidate::Saved(Box::new(
                saved.authorize(decoder, &cancel).map_err(|e| {
                    format!(
                        "Original retained. Source, JXL or preservation verification failed. {e}"
                    )
                })?,
            )),
            Candidate::Session(entry) => {
                if !matches!(entry.intent, RetryIntent::Move { .. }) {
                    let RetryReceipt::Verified(verified) = &entry.receipt else {
                        return Err("Original retained. Missing preservation evidence.".into());
                    };
                    verified
                        .recheck_preservation(decoder, &cancel)
                        .map_err(|error| {
                            format!("Original retained. Preservation verification failed. {error}")
                        })?;
                }
                Candidate::Session(entry)
            }
        };
        let expected = candidate.entry();
        let receipt = expected.receipt.commit();
        let previous = candidate.file_id(id);
        let file_id = catalog.retry_catalog_id(receipt.source_path(), previous)?;
        let claim = candidate.claim(id, &registry, journal)?;
        let (send, receive) = mpsc::channel();
        let result = (|| {
            {
                let _idle = coordinator.lock_for_original_action()?;
                expected.restore_catalog(&file_id, catalog, &cancel)?;
            }
            tauri::async_runtime::block_on(expected.execute(&file_id, runtime, &cancel, &send))
        })();
        drop(send);
        for notice in receive.try_iter() {
            notify(notice);
        }
        let uncertain = receipt.mutation_possible.load(Ordering::Acquire);
        if result.is_ok() || uncertain {
            if let Ok(current) = registry.get_retry(previous) {
                if current.receipt.commit().intent_path == receipt.intent_path {
                    let _ = registry.finish_retry(previous, &current);
                }
            }
        }
        if let Ok(completed) = &result {
            // Auxiliary display evidence uses the original checkpoint ID, even
            // when the live catalog assigned a new ID after restart.
            if store::save_outcome(journal, previous, receipt, completed).is_err() && expected.durable {
                return Err("The original action completed, but its result could not be saved. Review the listed files in Recovery.".into());
            }
        }
        if let Some(claim) = claim {
            claim.finish(result.is_ok(),receipt).map_err(|_| {
                "Retry status could not be saved. Review the original and recovery records before taking further action."
            })?;
        }
        if !expected.durable && result.is_ok() {
            // The plan may have synced even if the subsequent retry save failed.
            let _ = store::close_plan(receipt);
        }
        let mut updated = result.map_err(|error| {
            let advice = if uncertain {
                "Original action may have completed. Inspect recovery records before taking further action."
            } else {
                "Original retained. Check the original, published JXL and destination, then refresh Recovery."
            };
            format!("{advice} {error}")
        })?;
        updated.id = id.to_owned();
        Ok(updated)
    }
}
