//! The batch holds cleanup records until all encoding and publication workers
//! have drained. A durable intent transfers responsibility to recovery.
use super::StagedOutput;
use crate::source_identity::SourceIdentity;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, OnceLock,
};

#[derive(Default)]
pub(super) struct State {
    verified: OnceLock<SourceIdentity>,
    handed_off: AtomicBool,
}

pub(super) struct Unpublished {
    ownership: StagedOutput,
    state: Arc<State>,
}

impl Unpublished {
    pub(super) fn register(stage: &mut StagedOutput) -> Self {
        let state = Arc::new(State::default());
        stage.cleanup = Some(state.clone());
        // Keep only the original ownership evidence. This copy has no
        // publication binding and never leaves this private cleanup record.
        let ownership = StagedOutput {
            record: stage.record.clone(),
            publication: None,
            journal_path: stage.journal_path.clone(),
            journal_directory_identity: stage.journal_directory_identity.clone(),
            journal_record_identity: stage.journal_record_identity.clone(),
            cleanup: None,
            transfer_workspace: None,
        };
        Self { ownership, state }
    }

    pub(super) fn cleanup(&self) {
        if self.state.handed_off.load(Ordering::Acquire) {
            return;
        }
        if !self.ownership.path().exists() {
            return;
        }
        let expected = if let Some(verified) = self.state.verified.get() {
            // Timestamp preparation may have changed metadata. Require the
            // identical verified bytes and original device and file ID.
            let cancel = AtomicBool::new(false);
            let current = match crate::retry::retry_locked(&cancel, || {
                self.ownership.capture_after_encoding(&cancel)
            }) {
                Ok(current) => current,
                Err(error) => {
                    eprintln!("[JXL] Could not inspect an unpublished JXL stage at {}: {error}", self.ownership.path().display());
                    return;
                }
            };
            let id = current.identity();
            if id.device != verified.device
                || id.inode != verified.inode
                || id.size != verified.size
                || id.sha256 != verified.sha256
            {
                eprintln!("[JXL] Unpublished JXL stage changed and was retained at {}", self.ownership.path().display());
                return;
            }
            Some(id.clone())
        } else {
            None
        };
        // Removal also checks the journal, locks ancestors and rejects aliases.
        let cancel = AtomicBool::new(false);
        if let Err(error) = crate::retry::retry_locked(&cancel, || {
            crate::iff_preview_cleanup::remove_owned(&self.ownership, expected.as_ref())
        }) {
            eprintln!("[JXL] Could not clean an unpublished JXL stage at {}: {error}", self.ownership.path().display());
        }
    }
}

impl StagedOutput {
    pub(crate) fn remember_verified(&self, identity: &SourceIdentity) {
        if let Some(state) = &self.cleanup {
            let _ = state.verified.set(identity.clone());
        }
    }

    pub(crate) fn hand_off_to_recovery(&self) {
        if let Some(state) = &self.cleanup {
            state.handed_off.store(true, Ordering::Release);
        }
    }
}
