//! Session-only, bounded verified conversion receipts. Never reconstructed from journals.
use crate::output_commit::CommitReceipt;
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
};

pub struct ReviewReceipt {
    pub receipt: CommitReceipt,
    pub keep_if_not_smaller: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::atomic::AtomicBool};
    #[test]
    fn receipt_is_session_only_single_use_and_clear_invalidates_pending_review() {
        let root =
            std::env::temp_dir().join(format!("jxl-review-receipt-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"owned source").unwrap();
        let cancel = AtomicBool::new(false);
        let stage =
            crate::output_transaction::StagedOutput::create(&root, &root.join("journal")).unwrap();
        stage
            .write_bounded(b"verified output", 1024, &cancel)
            .unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = crate::source_identity::SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = crate::output_commit::commit_png(
            crate::pixel_conversion::ConvertedStage::fixture(
                stage,
                verified,
                source.clone(),
                snapshot,
            ),
            &source,
            &root.join("out.jxl"),
            &cancel,
        )
        .unwrap();
        let registry = ReceiptRegistry::default();
        let id = uuid::Uuid::new_v4().to_string();
        registry.insert(id.clone(), receipt, true).unwrap();
        let pending = registry.get(&id).unwrap();
        assert!(pending.keep_if_not_smaller);
        assert!(registry.get(&uuid::Uuid::new_v4().to_string()).is_err());
        registry.clear().unwrap();
        assert!(registry.consume(&id, &pending).is_err());
        let old = Arc::try_unwrap(pending).ok().unwrap();
        registry
            .insert(id.clone(), old.receipt, old.keep_if_not_smaller)
            .unwrap();
        let pending = registry.get(&id).unwrap();
        registry.consume(&id, &pending).unwrap();
        assert!(registry.consume(&id, &pending).is_err());
        assert!(registry.get(&id).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"owned source");
        fs::remove_dir_all(root).unwrap();
    }
}

#[derive(Default, Clone)]
pub struct ReceiptRegistry(
    Arc<Mutex<HashMap<String, Arc<ReviewReceipt>>>>,
    Arc<Mutex<HashMap<String, Arc<crate::original_action_retry::RetryEntry>>>>,
);

impl ReceiptRegistry {
    pub fn clear(&self) -> io::Result<()> {
        self.1
            .lock()
            .map_err(|_| io::Error::other("Retry receipts unavailable"))?
            .clear();
        self.0
            .lock()
            .map_err(|_| io::Error::other("Review receipts unavailable"))?
            .clear();
        Ok(())
    }
    pub fn insert_retry(
        &self,
        id: String,
        receipt: crate::original_action_retry::RetryReceipt,
        intent: crate::original_action_retry::RetryIntent,
        keep_if_not_smaller: bool,
    ) -> io::Result<()> {
        if receipt.commit().mutation_possible.load(std::sync::atomic::Ordering::Acquire) {
            // The transaction or helper may already have moved or removed it.
            return Ok(());
        }
        let mut entry = crate::original_action_retry::RetryEntry {
            durable: false,
            receipt,
            intent,
            keep_if_not_smaller,
        };
        entry.validate_intent()?;
        if uuid::Uuid::parse_str(&id).is_err() {
            return Err(io::Error::other("Invalid catalog ID"));
        }
        let mut entries = self
            .1
            .lock()
            .map_err(|_| io::Error::other("Retry receipts unavailable"))?;
        if entries.len() >= 10_000 || entries.contains_key(&id) {
            return Err(io::Error::other("Retry receipt capacity or duplicate ID"));
        }
        entry.durable = crate::original_retry_store::save(&id, &entry).is_ok();
        entries.insert(id, Arc::new(entry));
        Ok(())
    }
    pub fn retry_entries(&self) -> io::Result<Vec<crate::original_action_retry::RetryReview>> {
        let entries = self
            .1
            .lock()
            .map_err(|_| io::Error::other("Retry receipts unavailable"))?;
        let mut reviews: Vec<_> = entries.iter().map(|(id, entry)| entry.review(id)).collect();
        reviews.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(reviews)
    }
    pub fn get_retry(&self, id: &str) -> io::Result<Arc<crate::original_action_retry::RetryEntry>> {
        self.1
            .lock()
            .map_err(|_| io::Error::other("Retry receipts unavailable"))?
            .get(id)
            .cloned()
            .ok_or_else(|| {
                io::Error::other(
                    "No retryable verified session action; recovery records require review",
                )
            })
    }
    pub fn finish_retry(
        &self,
        id: &str,
        expected: &Arc<crate::original_action_retry::RetryEntry>,
    ) -> io::Result<()> {
        let mut entries = self
            .1
            .lock()
            .map_err(|_| io::Error::other("Retry receipts unavailable"))?;
        if !entries
            .get(id)
            .is_some_and(|current| Arc::ptr_eq(current, expected))
        {
            return Err(io::Error::other("Retry expired; refresh original review"));
        }
        entries.remove(id);
        Ok(())
    }
    pub fn insert(
        &self,
        id: String,
        receipt: CommitReceipt,
        keep_if_not_smaller: bool,
    ) -> io::Result<()> {
        if uuid::Uuid::parse_str(&id).is_err() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid catalog ID",
            ));
        }
        let mut entries = self
            .0
            .lock()
            .map_err(|_| io::Error::other("Review receipts unavailable"))?;
        if entries.len() >= 10_000 || entries.contains_key(&id) {
            return Err(io::Error::other("Review receipt capacity or duplicate ID"));
        }
        entries.insert(
            id,
            Arc::new(ReviewReceipt {
                receipt,
                keep_if_not_smaller,
            }),
        );
        Ok(())
    }
    pub fn get(&self, id: &str) -> io::Result<Arc<ReviewReceipt>> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("Review receipts unavailable"))?
            .get(id)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No verified session receipt"))
    }
    /// Consume exactly the reviewed entry; a new batch or concurrent action invalidates it.
    pub fn consume(
        &self,
        id: &str,
        expected: &Arc<ReviewReceipt>,
    ) -> io::Result<Arc<ReviewReceipt>> {
        let mut entries = self
            .0
            .lock()
            .map_err(|_| io::Error::other("Review receipts unavailable"))?;
        if !entries
            .get(id)
            .is_some_and(|current| Arc::ptr_eq(current, expected))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Review receipt changed or was already used",
            ));
        }
        entries
            .remove(id)
            .ok_or_else(|| io::Error::other("Review receipt unavailable"))
    }
}
