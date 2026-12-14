//! Private, explicitly selected Electron-data inventory. This is read-only and
//! cannot copy, persist, resume, or authorize any file action.
//!
//! Electron does not cooperate with a Tauri lock, so ordinary writable
//! profiles cannot be proven quiescent by checking a process list or a single
//! filesystem snapshot. Strict callers therefore receive an error; review-only
//! callers receive an explicit unverified-consistency status and must not use
//! the result to authorize recovery. No IPC endpoint exposes this module.
use crate::{
    electron_original_import::{assess_electron_originals, ElectronJournalAssessment},
    electron_queue_import::{assess_electron_queue, ElectronQueueAssessment},
    output_commit::journal_io::LockedDirectory,
    settings::Settings,
    settings_migration::import_electron_settings,
};
use std::{
    collections::HashSet,
    io,
    path::{Component, Path, PathBuf},
};

const MAX_QUEUES: usize = 32;
const MAX_QUEUE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsistencyRequirement {
    RequireWriterExcluded,
    ReadOnlyReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consistency {
    UnverifiedConcurrentWriter,
}

pub struct Selection {
    pub profile_root: PathBuf,
    pub settings: Option<PathBuf>,
    pub queues: Vec<PathBuf>,
    pub original_actions: Option<PathBuf>,
}

pub struct ElectronMigrationInventory {
    pub consistency: Consistency,
    /// The selection may omit records and is not a complete profile inventory.
    pub selection_is_not_comprehensive: bool,
    /// A candidate only; saving it requires a separate future user-controlled flow.
    pub settings: Option<Settings>,
    pub queues: Vec<ElectronQueueAssessment>,
    pub original_actions: Option<ElectronJournalAssessment>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
fn direct_child(root: &Path, child: &Path) -> bool {
    child.is_absolute()
        && child.parent() == Some(root)
        && child.file_name().is_some()
        && !child
            .components()
            .any(|part| matches!(part, Component::CurDir | Component::ParentDir))
}

/// Strict mode intentionally refuses: no supported lock proves Electron is
/// unable to start or write during this operation. Review mode is explicitly
/// non-atomic, never treats recorded identities as verified, and cannot act.
pub fn assess_selection(
    selection: &Selection,
    requirement: ConsistencyRequirement,
) -> io::Result<ElectronMigrationInventory> {
    if requirement == ConsistencyRequirement::RequireWriterExcluded {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "Cannot rule out a concurrent Electron writer",
        ));
    }
    let root = &selection.profile_root;
    if !root.is_absolute()
        || root
            .components()
            .any(|part| matches!(part, Component::CurDir | Component::ParentDir))
    {
        return Err(invalid("Profile path must be absolute and unambiguous"));
    }
    if selection.queues.len() > MAX_QUEUES {
        return Err(invalid("Too many selected checkpoints"));
    }
    if selection.settings.as_ref().is_some_and(|p| {
        !direct_child(root, p) || p.file_name().and_then(|n| n.to_str()) != Some("settings.json")
    }) {
        return Err(invalid("Settings path is outside the selected profile"));
    }
    if selection.original_actions.as_ref().is_some_and(|p| {
        !direct_child(root, p) || p.file_name().and_then(|n| n.to_str()) != Some("original-actions")
    }) {
        return Err(invalid(
            "Original-action path is outside the selected profile",
        ));
    }
    let mut unique = HashSet::new();
    for path in &selection.queues {
        if !direct_child(root, path) || !unique.insert(path.to_string_lossy().to_ascii_lowercase())
        {
            return Err(invalid("Duplicate or out-of-profile checkpoint"));
        }
    }
    let locked = LockedDirectory::open(root)?;
    // Hold selected file handles through the assessment. These handles deny
    // writes and replacement of existing files; newly created directory entries
    // remain possible, which is why overall consistency is never asserted.
    let mut guards = Vec::new();
    let mut queue_bytes = 0u64;
    if let Some(path) = &selection.settings {
        let file = locked.read_locked(path)?;
        if file.metadata()?.len() > MAX_SETTINGS_BYTES {
            return Err(invalid("Selected settings exceed size limit"));
        }
        guards.push(file);
    }
    for path in &selection.queues {
        let file = locked.read_locked(path)?;
        queue_bytes = queue_bytes
            .checked_add(file.metadata()?.len())
            .ok_or_else(|| invalid("Checkpoint size overflow"))?;
        if queue_bytes > MAX_QUEUE_BYTES {
            return Err(invalid("Selected checkpoints exceed total size limit"));
        }
        guards.push(file);
    }
    let settings = selection
        .settings
        .as_deref()
        .map(import_electron_settings)
        .transpose()?;
    let queues = selection
        .queues
        .iter()
        .map(|path| assess_electron_queue(path))
        .collect::<io::Result<Vec<_>>>()?;
    let original_actions = selection
        .original_actions
        .as_deref()
        .map(assess_electron_originals)
        .transpose()?;
    Ok(ElectronMigrationInventory {
        consistency: Consistency::UnverifiedConcurrentWriter,
        selection_is_not_comprehensive: true,
        settings,
        queues,
        original_actions,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{queue_recovery::Disposition, settings::Settings};
    use serde_json::json;
    use std::fs;
    fn fixture() -> Selection {
        let root =
            std::env::temp_dir().join(format!("jxl-electron-inventory-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let settings = root.join("settings.json");
        let values = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        fs::write(&settings, serde_json::to_vec(&values).unwrap()).unwrap();
        let queue = root.join("batch-queue.json");
        let id = uuid::Uuid::new_v4().to_string();
        let content = json!({"version":1,"settings":values,"files":[{"id":id,"path":root.join("image.png"),"name":"image.png","directory":root,"extension":".png","size":1}],"states":{id.clone():"pending"},"modified":{id:0}});
        fs::write(&queue, serde_json::to_vec(&content).unwrap()).unwrap();
        let originals = root.join("original-actions");
        fs::create_dir(&originals).unwrap();
        Selection {
            profile_root: root,
            settings: Some(settings),
            queues: vec![queue],
            original_actions: Some(originals),
        }
    }
    #[test]
    fn review_is_explicitly_unverified_and_never_modifies_sources() {
        let selection = fixture();
        let settings = fs::read(selection.settings.as_ref().unwrap()).unwrap();
        let queue = fs::read(&selection.queues[0]).unwrap();
        let result = assess_selection(&selection, ConsistencyRequirement::ReadOnlyReview).unwrap();
        assert_eq!(result.consistency, Consistency::UnverifiedConcurrentWriter);
        assert!(result.selection_is_not_comprehensive);
        assert_eq!(
            result.queues[0].assessment.entries[0].disposition,
            Disposition::IdentityUnverified
        );
        assert!(result.settings.is_some());
        assert!(result.original_actions.unwrap().reviews.is_empty());
        assert_eq!(fs::read(selection.settings.unwrap()).unwrap(), settings);
        assert_eq!(fs::read(&selection.queues[0]).unwrap(), queue);
        assert!(!selection.profile_root.join("image.png").exists());
        fs::remove_dir_all(selection.profile_root).unwrap();
    }
    #[test]
    fn strict_mode_refuses_unprovable_quiescence() {
        let selection = fixture();
        assert!(
            assess_selection(&selection, ConsistencyRequirement::RequireWriterExcluded).is_err()
        );
        fs::remove_dir_all(selection.profile_root).unwrap();
    }
    #[test]
    fn rejects_duplicates_and_outside_paths() {
        let mut selection = fixture();
        selection.queues.push(selection.queues[0].clone());
        assert!(assess_selection(&selection, ConsistencyRequirement::ReadOnlyReview).is_err());
        selection.queues.clear();
        selection.settings = Some(std::env::temp_dir().join("settings.json"));
        assert!(assess_selection(&selection, ConsistencyRequirement::ReadOnlyReview).is_err());
        fs::remove_dir_all(selection.profile_root).unwrap();
    }
    #[test]
    fn malformed_settings_fail_without_modification() {
        let selection = fixture();
        let path = selection.settings.as_ref().unwrap();
        fs::write(path, b"malformed").unwrap();
        assert!(assess_selection(&selection, ConsistencyRequirement::ReadOnlyReview).is_err());
        assert_eq!(fs::read(path).unwrap(), b"malformed");
        fs::remove_dir_all(selection.profile_root).unwrap();
    }
    #[test]
    fn retains_unresolved_journal_fragments_as_explicit_issues() {
        let selection = fixture();
        let journal = selection.original_actions.as_ref().unwrap();
        let name = format!("{}.{}.tmp", uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let path = journal.join(&name);
        fs::write(&path, b"unfinished").unwrap();
        let result = assess_selection(&selection, ConsistencyRequirement::ReadOnlyReview).unwrap();
        assert!(result
            .original_actions
            .unwrap()
            .issues
            .iter()
            .any(|issue| issue.name == name));
        assert_eq!(fs::read(path).unwrap(), b"unfinished");
        fs::remove_dir_all(selection.profile_root).unwrap();
    }
}
