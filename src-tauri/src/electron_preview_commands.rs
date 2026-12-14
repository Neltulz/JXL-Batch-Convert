//! User-initiated, read-only Electron history preview. The renderer can request
//! a native folder picker but cannot supply a path. This is not import, recovery,
//! or permission for any file action.
use crate::{
    electron_migration_inventory::{assess_selection, ConsistencyRequirement, Selection},
    output_commit::journal_io::LockedDirectory,
};
use serde::Serialize;
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

const MAX_PROFILE_ENTRIES: usize = 4096;
#[derive(Default)]
pub struct ElectronPreviewState {
    picker: AtomicBool,
    selection: Mutex<Option<PreviewToken>>,
}
struct PreviewToken {
    token: String,
    path: PathBuf,
    identity: crate::source_identity::SourceIdentity,
    settings: crate::settings::Settings,
    issued: Instant,
}
struct PickerGuard<'a>(&'a AtomicBool);
impl Drop for PickerGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewQueue {
    source_path: PathBuf,
    archived: bool,
    entries: Vec<crate::queue_recovery::Entry>,
    unverified_result_count: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElectronHistoryPreview {
    profile_path: PathBuf,
    consistency: &'static str,
    selection_is_not_comprehensive: bool,
    settings: Option<crate::settings::Settings>,
    settings_token: Option<String>,
    #[serde(skip)]
    token_data: Option<PreviewToken>,
    queues: Vec<PreviewQueue>,
    original_reviews: Vec<crate::electron_original_import::ElectronOriginalReview>,
    issues: Vec<crate::electron_original_import::JournalIssue>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// The caller must have obtained `root` from a trusted native picker.
fn preview_profile(root: &Path) -> io::Result<ElectronHistoryPreview> {
    let _locked = LockedDirectory::open(root)?;
    let mut settings = None;
    let mut queues = Vec::new();
    let mut original_actions = None;
    let mut issues = Vec::new();
    let mut count = 0usize;
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        count += 1;
        if count > MAX_PROFILE_ENTRIES {
            return Err(invalid("Profile contains too many entries"));
        }
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| invalid("Profile contains an unrecognized filename"))?;
        match name {
            "settings.json" => settings = Some(entry.path()),
            "batch-queue.json" => queues.push(entry.path()),
            "original-actions" => original_actions = Some(entry.path()),
            value
                if value.starts_with("batch-queue.json.archived-") && value.ends_with(".json") =>
            {
                queues.push(entry.path())
            }
            value
                if value.starts_with("batch-queue.json.")
                    || value.starts_with("settings.json.")
                    || [
                        "generated-outputs.jsonl",
                        "queue-history-visibility.json",
                        "window-state.json",
                    ]
                    .contains(&value) =>
            {
                issues.push(crate::electron_original_import::JournalIssue {
                    name: value.into(),
                    message: "This profile entry was not inspected and remains unchanged.".into(),
                })
            }
            _ => (), // Electron browser caches and unrelated files are outside this preview.
        }
    }
    queues.sort();
    let selection = Selection {
        profile_root: root.to_path_buf(),
        settings,
        queues,
        original_actions,
    };
    let inventory = assess_selection(&selection, ConsistencyRequirement::ReadOnlyReview)?;
    let token_data = match (&selection.settings, &inventory.settings) {
        (Some(path), Some(candidate)) => {
            // Hold the selected file against replacement while checking that
            // its current contents still match the values shown to the user.
            let _file = _locked.read_locked(path)?;
            if crate::settings_migration::import_electron_settings(path)? != *candidate {
                return Err(invalid("Electron settings changed during preview"));
            }
            let cancel = AtomicBool::new(false);
            let snapshot = crate::source_identity::SourceSnapshot::capture(path, &cancel)?;
            snapshot.assert_unchanged(&cancel)?;
            Some(PreviewToken {
                token: uuid::Uuid::new_v4().to_string(),
                path: path.clone(),
                identity: snapshot.identity.clone(),
                settings: candidate.clone(),
                issued: Instant::now(),
            })
        }
        (None, None) => None,
        _ => return Err(invalid("Electron settings preview is incomplete")),
    };
    let queues = inventory
        .queues
        .into_iter()
        .map(|queue| PreviewQueue {
            source_path: queue.source_path,
            archived: queue.archived,
            entries: queue.assessment.entries,
            unverified_result_count: queue.untrusted_results.len(),
        })
        .collect();
    let original_reviews = if let Some(journal) = inventory.original_actions {
        issues.extend(journal.issues);
        journal.reviews
    } else {
        Vec::new()
    };
    Ok(ElectronHistoryPreview {
        profile_path: root.to_path_buf(),
        consistency: "unverifiedConcurrentWriter",
        selection_is_not_comprehensive: inventory.selection_is_not_comprehensive,
        settings: inventory.settings,
        settings_token: token_data.as_ref().map(|value| value.token.clone()),
        token_data,
        queues,
        original_reviews,
        issues,
    })
}

#[tauri::command]
pub async fn preview_electron_history(
    window: WebviewWindow,
    state: State<'_, ElectronPreviewState>,
) -> Result<Option<ElectronHistoryPreview>, String> {
    if window.label() != "main" {
        return Err("Untrusted window.".into());
    }
    state
        .picker
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "A history preview is already open.".to_owned())?;
    let _guard = PickerGuard(&state.picker);
    *state
        .selection
        .lock()
        .map_err(|_| "History preview unavailable.")? = None;
    let selected = tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Choose the Electron data folder")
            .blocking_pick_folder()
    })
    .await
    .map_err(|_| "Could not open the folder picker.".to_owned())?;
    let Some(selected) = selected else {
        return Ok(None);
    };
    let root = selected
        .into_path()
        .map_err(|_| "The selected folder is not a local path.".to_owned())?;
    let mut result = tauri::async_runtime::spawn_blocking(move || preview_profile(&root))
        .await
        .map_err(|_| "Unable to inspect the selected folder.".to_owned())?
        .map_err(|error| {
            format!("History preview failed; selected files remain unchanged: {error}")
        })?;
    *state
        .selection
        .lock()
        .map_err(|_| "History preview unavailable.")? = result.token_data.take();
    Ok(Some(result))
}

/// A token is bound to one inspected source and is consumed on each valid
/// import attempt. No renderer-provided path is accepted.
fn import_preview(
    state: &ElectronPreviewState,
    service: &crate::settings_commands::SettingsService,
    token: &str,
) -> Result<crate::settings::Settings, String> {
    let selected = {
        let mut selection = state
            .selection
            .lock()
            .map_err(|_| "Settings preview unavailable.")?;
        if !selection.as_ref().is_some_and(|entry| entry.token == token) {
            return Err("Settings preview expired; choose the folder again.".into());
        }
        selection.take().unwrap()
    };
    if selected.issued.elapsed() > Duration::from_secs(600) {
        return Err("Settings preview expired; choose the folder again.".into());
    }
    let parent = selected
        .path
        .parent()
        .ok_or("Settings source unavailable.")?;
    let directory = LockedDirectory::open(parent)
        .map_err(|_| "Settings source unavailable; choose the folder again.")?;
    let _file = directory
        .read_locked(&selected.path)
        .map_err(|_| "Settings source changed or is locked; choose the folder again.")?;
    let cancel = AtomicBool::new(false);
    let snapshot = crate::source_identity::SourceSnapshot::capture(&selected.path, &cancel)
        .map_err(|_| "Settings source changed; choose the folder again.")?;
    if snapshot.identity != selected.identity {
        return Err("Settings source changed; choose the folder again.".into());
    }
    let current = crate::settings_migration::import_electron_settings(&selected.path)
        .map_err(|_| "Settings source changed; choose the folder again.")?;
    if current != selected.settings {
        return Err("Settings source changed; choose the folder again.".into());
    }
    snapshot
        .assert_unchanged(&cancel)
        .map_err(|_| "Settings source changed; choose the folder again.")?;
    service.import_candidate(&current)
}

#[tauri::command]
pub async fn import_previewed_electron_settings(
    window: WebviewWindow,
    state: State<'_, ElectronPreviewState>,
    service: State<'_, Arc<crate::settings_commands::SettingsService>>,
    token: String,
) -> Result<crate::settings::Settings, String> {
    if window.label() != "main" {
        return Err("Untrusted window.".into());
    }
    if !uuid::Uuid::parse_str(&token).is_ok_and(|value| value.to_string() == token) {
        return Err("Invalid settings preview token.".into());
    }
    // Consume the token before starting the worker, preventing parallel reuse.
    // State is managed for the lifetime of the app; its Arc retains the source.
    let selected = {
        let mut slot = state
            .selection
            .lock()
            .map_err(|_| "Settings preview unavailable.")?;
        if !slot.as_ref().is_some_and(|entry| entry.token == token) {
            return Err("Settings preview expired; choose the folder again.".into());
        }
        slot.take().unwrap()
    };
    let temporary = ElectronPreviewState {
        picker: AtomicBool::new(false),
        selection: Mutex::new(Some(selected)),
    };
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || import_preview(&temporary, &service, &token))
        .await
        .map_err(|_| "Settings import failed.".to_owned())?
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    #[test]
    fn preview_is_unverified_and_preserves_selected_files() {
        let root = std::env::temp_dir().join(format!("jxl-preview-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let settings = serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap();
        let settings_bytes = serde_json::to_vec(&settings).unwrap();
        fs::write(root.join("settings.json"), &settings_bytes).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let checkpoint = json!({"version":1,"settings":settings,"files":[{"id":id,"path":root.join("input.png"),"name":"input.png","directory":root,"extension":".png","size":3}],"states":{id.clone():"pending"},"modified":{id:0}});
        let bytes = serde_json::to_vec(&checkpoint).unwrap();
        fs::write(root.join("batch-queue.json"), &bytes).unwrap();
        let journal = root.join("original-actions");
        fs::create_dir(&journal).unwrap();
        fs::write(journal.join("unknown.tmp"), b"retain").unwrap();
        let preview = preview_profile(&root).unwrap();
        assert_eq!(preview.consistency, "unverifiedConcurrentWriter");
        assert_eq!(preview.queues.len(), 1);
        assert_eq!(preview.queues[0].entries.len(), 1);
        assert_eq!(preview.issues.len(), 1);
        assert_eq!(
            fs::read(root.join("settings.json")).unwrap(),
            settings_bytes
        );
        assert_eq!(fs::read(root.join("batch-queue.json")).unwrap(), bytes);
        assert_eq!(fs::read(journal.join("unknown.tmp")).unwrap(), b"retain");
        assert!(!root.join("input.png").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_selected_checkpoint_is_explicit_failure_and_preserved() {
        let root = std::env::temp_dir().join(format!("jxl-preview-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let path = root.join("batch-queue.json");
        fs::write(&path, b"bad").unwrap();
        assert!(preview_profile(&root).is_err());
        assert_eq!(fs::read(path).unwrap(), b"bad");
        fs::remove_dir_all(root).unwrap();
    }
    fn import_fixture() -> (
        PathBuf,
        ElectronPreviewState,
        crate::settings_commands::SettingsService,
        String,
        Vec<u8>,
    ) {
        let root = std::env::temp_dir().join(format!("jxl-import-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let path = root.join("settings.json");
        let mut settings =
            serde_json::to_value(crate::settings::Settings::defaults("old.exe", 4)).unwrap();
        settings["originalAction"] = "delete".into();
        settings["protectedOriginalAction"] = "archive".into();
        settings["protectOriginals"] = false.into();
        settings["existingAction"] = "overwrite".into();
        let bytes = serde_json::to_vec(&settings).unwrap();
        fs::write(&path, &bytes).unwrap();
        let mut preview = preview_profile(&root).unwrap();
        let token = preview.settings_token.clone().unwrap();
        let state = ElectronPreviewState {
            picker: AtomicBool::new(false),
            selection: Mutex::new(preview.token_data.take()),
        };
        let service = crate::settings_commands::SettingsService::new(
            root.join("tauri"),
            "bundled.exe".into(),
            4,
        )
        .unwrap();
        (root, state, service, token, bytes)
    }
    #[test]
    fn importing_unchanged_preview_is_create_only_and_forces_safe_settings() {
        let (root, state, service, token, bytes) = import_fixture();
        let settings =
            serde_json::to_value(import_preview(&state, &service, &token).unwrap()).unwrap();
        assert_eq!(settings["originalAction"], "keep");
        assert_eq!(settings["protectedOriginalAction"], "keep");
        assert_eq!(settings["protectOriginals"], true);
        assert_eq!(settings["existingAction"], "rename-new");
        assert_eq!(settings["cjxlPath"], "bundled.exe");
        assert!(import_preview(&state, &service, &token).is_err());
        assert_eq!(fs::read(root.join("settings.json")).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn changed_source_invalidates_and_consumes_token() {
        let (root, state, service, token, _) = import_fixture();
        let path = root.join("settings.json");
        fs::write(&path, b"changed").unwrap();
        assert!(import_preview(&state, &service, &token).is_err());
        assert!(import_preview(&state, &service, &token).is_err());
        assert!(!root.join("tauri/tauri-settings-v1.json").exists());
        assert_eq!(fs::read(path).unwrap(), b"changed");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn existing_tauri_settings_are_never_replaced() {
        let (root, state, service, token, bytes) = import_fixture();
        let dir = root.join("tauri");
        fs::create_dir(&dir).unwrap();
        let target = dir.join("tauri-settings-v1.json");
        fs::write(&target, b"existing data").unwrap();
        assert!(import_preview(&state, &service, &token).is_err());
        assert_eq!(fs::read(target).unwrap(), b"existing data");
        assert_eq!(fs::read(root.join("settings.json")).unwrap(), bytes);
        assert!(import_preview(&state, &service, &token).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn identical_source_replacement_invalidates_token() {
        let (root, state, service, token, bytes) = import_fixture();
        let path = root.join("settings.json");
        fs::rename(&path, root.join("original-copy.json")).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(import_preview(&state, &service, &token).is_err());
        assert!(!root.join("tauri/tauri-settings-v1.json").exists());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn expired_token_is_consumed_without_creating_settings() {
        let (root, state, service, token, bytes) = import_fixture();
        state.selection.lock().unwrap().as_mut().unwrap().issued =
            Instant::now() - Duration::from_secs(601);
        assert!(import_preview(&state, &service, &token).is_err());
        assert!(import_preview(&state, &service, &token).is_err());
        assert!(!root.join("tauri/tauri-settings-v1.json").exists());
        assert_eq!(fs::read(root.join("settings.json")).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn locked_source_fails_closed_and_consumes_token() {
        use std::os::windows::fs::OpenOptionsExt;
        let (root, state, service, token, bytes) = import_fixture();
        let path = root.join("settings.json");
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(import_preview(&state, &service, &token).is_err());
        drop(locked);
        assert!(import_preview(&state, &service, &token).is_err());
        assert!(!root.join("tauri/tauri-settings-v1.json").exists());
        assert_eq!(fs::read(path).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
}
