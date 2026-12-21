//! Narrow settings commands for the main Tauri window.
//!
//! The caller constructs one managed service with Tauri's own app-data
//! directory. Electron's data is never automatically opened or modified.
//! Bootstrap inventories supported queue and review records without taking any
//! action. Unsupported or unreadable recovery data fails closed; unimported
//! Electron data is never modified.

use crate::settings::{Settings, SettingsStore};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};
use tauri::{AppHandle, State, WebviewWindow};

const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
// Disk only. A bundled selection follows the current installation. A custom
// path always stays literal and still requires a live native-picker grant.
const BUNDLED_ENCODER: &str = "bundled://cjxl";

pub struct SettingsService {
    store: SettingsStore,
    directory: PathBuf,
    default_encoder: String,
    logical_threads: usize,
}

impl SettingsService {
    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }
    /// `directory` must be supplied by Tauri's app-data path resolver, not by
    /// the renderer. Call this once and register the instance as managed state.
    pub fn new(
        directory: PathBuf,
        default_encoder: String,
        logical_threads: usize,
    ) -> io::Result<Self> {
        if !directory.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Settings directory must be absolute",
            ));
        }
        Ok(Self {
            store: SettingsStore::new(directory.clone()),
            directory,
            default_encoder,
            logical_threads: logical_threads.max(1),
        })
    }

    pub(crate) fn ensure_settings_file(&self) -> Result<PathBuf, String> {
        let path = self.directory.join("tauri-settings-v1.json");
        match self.store.load().map_err(|_| "Unable to read settings.")? {
            Some(_) => {}
            None => {
                if self.store.save_new(&self.for_storage(&self.defaults())).is_err() {
                    // Another writer may have created it while we were preparing it.
                    self.store
                        .load()
                        .map_err(|_| "Unable to read settings.")?
                        .ok_or("Unable to create settings.")?;
                }
            }
        }
        Ok(path)
    }

    fn defaults(&self) -> Settings {
        Settings::defaults(&self.default_encoder, self.logical_threads)
    }

    fn is_bundled(&self, settings: &Settings) -> bool {
        crate::encoder_binding::require_bundled(settings, Path::new(&self.default_encoder)).is_ok()
    }

    fn for_storage(&self, settings: &Settings) -> Settings {
        if self.is_bundled(settings) {
            settings.clone().with_encoder_path(BUNDLED_ENCODER)
        } else {
            settings.clone()
        }
    }

    /// This preliminary check is not a defense against an attacker swapping a
    /// path after inspection. Do not expose commands until handle-based checks
    /// and cross-process coordination are added to the underlying store.
    fn check_existing(&self) -> io::Result<()> {
        check_existing_file(&self.directory.join("tauri-settings-v1.json"))
    }

    pub fn load(&self) -> io::Result<Settings> {
        self.check_existing()?;
        let settings = self.store.load()?.unwrap_or_else(|| self.defaults());
        // Normalize legacy spellings too, so the path matches capability reports.
        if settings.encoder_path() == BUNDLED_ENCODER || self.is_bundled(&settings) {
            return Ok(settings.with_encoder_path(&self.default_encoder));
        }
        Ok(settings)
    }

    pub fn save(&self, value: Value) -> Result<Settings, String> {
        let settings = Settings::parse(value).map_err(|_| "Invalid settings.")?;
        if settings.encoder_path() == BUNDLED_ENCODER {
            return Err("Invalid encoder path.".into());
        }
        self.check_existing()
            .map_err(|_| "Unable to safely inspect saved settings.")?;
        self.store.save(&self.for_storage(&settings)).map_err(|_| {
            "Unable to finish saving settings safely; review any retained transaction files."
        })?;
        Ok(settings)
    }

    pub fn reset(&self) -> Result<Settings, String> {
        let settings = self.defaults();
        self.check_existing()
            .map_err(|_| "Unable to safely inspect saved settings.")?;
        self.store.save(&self.for_storage(&settings)).map_err(|_| {
            "Unable to finish resetting settings safely; review any retained transaction files."
        })?;
        Ok(settings)
    }

    /// Import is strictly create-only; existing Tauri settings are preserved.
    pub fn import_candidate(&self, candidate: &Settings) -> Result<Settings, String> {
        let mut value = serde_json::to_value(candidate).map_err(|_| "Invalid settings.")?;
        value["cjxlPath"] = self.default_encoder.clone().into();
        value["originalAction"] = "keep".into();
        value["protectedOriginalAction"] = "keep".into();
        value["protectOriginals"] = true.into();
        value["existingAction"] = "rename-new".into();
        let safe = Settings::parse(value).map_err(|_| "Invalid settings.")?;
        self.store.save_new(&self.for_storage(&safe)).map_err(|_| "Tauri settings already exist or could not be created; existing settings were not replaced.".to_owned())?;
        Ok(safe)
    }
}

fn check_existing_file(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Settings path is a reparse point",
                    ));
                }
            }
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.len() > MAX_SETTINGS_BYTES
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Settings file is invalid or too large",
                ));
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn validate_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("This window cannot change settings.".into());
    }
    Ok(())
}

#[derive(Default)]
struct RecoveryInventory {
    entries: Vec<Value>,
    previous_results: Vec<(String, Value)>,
    original_reviews: Vec<(String, Value)>,
    archived_queues: Vec<Value>,
    recycle_reviews: Vec<Value>,
    counts: Option<Value>,
}

fn invalid_recovery() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Recovery data cannot be safely presented",
    )
}

fn bounded_read(
    directory: &crate::output_commit::journal_io::LockedDirectory,
    path: &Path,
    limit: u64,
) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    directory
        .read_locked(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid_recovery());
    }
    Ok(bytes)
}

fn valid_path(value: &str) -> bool {
    let path = Path::new(value);
    path.is_absolute()
        && value.encode_utf16().count() <= 32767
        && !path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
}

fn reviewed_original(record: &Value) -> io::Result<Value> {
    let object = record.as_object().ok_or_else(invalid_recovery)?;
    for key in [
        "id",
        "fileId",
        "sourcePath",
        "outputPath",
        "status",
        "message",
    ] {
        if !object
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty() && s.len() <= 32767)
        {
            return Err(invalid_recovery());
        }
    }
    for key in ["sourcePath", "outputPath"] {
        if !valid_path(object[key].as_str().unwrap()) {
            return Err(invalid_recovery());
        }
    }
    let reasons = object
        .get("reasons")
        .and_then(Value::as_array)
        .ok_or_else(invalid_recovery)?;
    if reasons.len() > 128
        || reasons
            .iter()
            .any(|r| !r.as_str().is_some_and(|s| s.len() <= 4096))
    {
        return Err(invalid_recovery());
    }
    let mut result = json!({"id":object["id"],"fileId":object["fileId"],"sourcePath":object["sourcePath"],"outputPath":object["outputPath"],"status":"blocked","reasons":reasons,"message":"Recovery record requires review; no original action was resumed."});
    for key in ["destinationPath", "stagingPath"] {
        if let Some(value) = object.get(key) {
            if !value.as_str().is_some_and(valid_path) {
                return Err(invalid_recovery());
            }
            result[key] = value.clone();
        }
    }
    Ok(result)
}

fn reviewed_result(result: &Value) -> io::Result<Value> {
    let mut result = result.clone();
    let object = result.as_object_mut().ok_or_else(invalid_recovery)?;
    if !object
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|s| s.len() <= 32767)
        || !matches!(
            object.get("status").and_then(Value::as_str),
            Some("success" | "error" | "skipped" | "needs-review")
        )
    {
        return Err(invalid_recovery());
    }
    for key in ["message", "reviewIssue"] {
        if object
            .get(key)
            .is_some_and(|v| !v.as_str().is_some_and(|s| s.len() <= 32767))
        {
            return Err(invalid_recovery());
        }
    }
    if object
        .get("outputPath")
        .is_some_and(|v| !v.as_str().is_some_and(valid_path))
    {
        return Err(invalid_recovery());
    }
    for key in ["inputBytes", "outputBytes"] {
        if object
            .get(key)
            .is_some_and(|v| !v.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0))
        {
            return Err(invalid_recovery());
        }
    }
    if let Some(original) = object.get("original") {
        object.insert("original".into(), reviewed_original(original)?);
    }
    Ok(result)
}

/// Read only the known recovery formats; unsupported records block startup.
fn inventory_recovery(directory: &Path) -> io::Result<RecoveryInventory> {
    match std::fs::symlink_metadata(directory) {
        Ok(metadata) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "App data is a reparse point",
                    ));
                }
            }
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "App data is not a regular directory",
                ));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(RecoveryInventory::default())
        }
        Err(error) => return Err(error),
    }
    let locked = crate::output_commit::journal_io::LockedDirectory::open(directory)?;
    let entries = std::fs::read_dir(directory)?;
    let mut inventory = RecoveryInventory::default();
    #[cfg(windows)]
    let outcomes = crate::original_retry_store::Outcomes::open(&directory.join("batch-journal"));
    let mut reviews_seen = HashSet::new();
    let mut archive_bytes = 0usize;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Unrecognized app-data entry")
        })?;
        if name == "tauri-settings-v1.lock" {
            check_existing_file(&entry.path())?;
        } else if name == "batch-queue.json" {
            let bytes = bounded_read(&locked, &entry.path(), 64 * 1024 * 1024)?;
            let assessment = crate::queue_recovery::assess(&bytes, &HashMap::new())?;
            let checkpoint: crate::checkpoint::Checkpoint =
                serde_json::from_slice(&bytes).map_err(|_| invalid_recovery())?;
            let (mut pending, mut uncertain, mut finished, mut needs_review) =
                (0u64, 0u64, 0u64, 0u64);
            for item in assessment.entries {
                match item.state {
                    crate::checkpoint::QueueState::Pending => pending += 1,
                    crate::checkpoint::QueueState::Active => uncertain += 1,
                    _ if item.review_issue.is_some() => needs_review += 1,
                    _ => finished += 1,
                }
                inventory
                    .entries
                    .push(serde_json::to_value(item).map_err(|_| invalid_recovery())?);
            }
            for (id, result) in &checkpoint.results {
                let result = reviewed_result(result)?;
                // Keep dismissal keys stable when the displayed action changes.
                let key = crate::history_visibility::result_key(id, &result)?;
                #[cfg(windows)]
                let result = outcomes.reconcile(id, checkpoint.identities.get(id), result);
                inventory.previous_results.push((key, result));
            }
            inventory.counts = Some(
                json!({"pending":pending,"uncertain":uncertain,"finished":finished,"needsReview":needs_review}),
            );
        } else if let Some(id) = name
            .strip_prefix("batch-queue.json.archived-")
            .and_then(|value| value.strip_suffix(".json"))
        {
            // Old history is optional display data. Bound the work without
            // making startup fail when archives are numerous or unreadable.
            if !uuid::Uuid::parse_str(id).is_ok_and(|value| value.to_string() == id)
                || inventory.archived_queues.len() >= 32 { continue; }
            let Ok(bytes) = bounded_read(&locked, &entry.path(), 64 * 1024 * 1024) else { continue; };
            let Some(total) = archive_bytes.checked_add(bytes.len()) else { continue; };
            if total > 128 * 1024 * 1024 { continue; }
            let Ok(assessment) = crate::queue_recovery::assess(&bytes, &HashMap::new()) else { continue; };
            let Ok(checkpoint) = serde_json::from_slice::<crate::checkpoint::Checkpoint>(&bytes) else { continue; };
            archive_bytes = total;
            let files: Vec<Value> = assessment
                .entries
                .iter()
                .filter_map(|item| match item.state {
                    crate::checkpoint::QueueState::Pending
                    | crate::checkpoint::QueueState::Active => {
                        Some(json!({"path":item.path,"state":item.state}))
                    }
                    _ => None,
                })
                .collect();
            let entries =
                serde_json::to_value(&assessment.entries).map_err(|_| invalid_recovery())?;
            let results = checkpoint
                .results
                .iter()
                .map(|(_file_id, result)| {
                    let result = reviewed_result(result)?;
                    #[cfg(windows)]
                    let result = outcomes.reconcile(_file_id, checkpoint.identities.get(_file_id), result);
                    Ok(result)
                })
                .collect::<io::Result<Vec<_>>>()?;
            inventory.archived_queues.push(json!({"id":id,"path":entry.path(),"files":files,"results":results,"recoveryEntries":entries}));
        } else if name == "batch-journal" || name == "batch-scratch" {
            inventory
                .entries
                .extend(crate::batch_artifact_inventory::inventory(
                    &entry.path(),
                    name == "batch-journal",
                )?);
            #[cfg(windows)]
            if name == "batch-journal" {
                for review in crate::recycle_native_review::enumerate(&entry.path())? {
                    let disposition = match review.disposition {
                        "shell-returned-unverified" => "handoff-returned-unverified",
                        "handoff-attempted-unknown" => "handoff-attempted-unknown",
                        "interrupted-needs-review" => "intent-outcome-unknown",
                        "staged-needs-review" => "staged-needs-review",
                        _ => "invalid-needs-review",
                    };
                    inventory.recycle_reviews.push(json!({
                        "id": review.id, "disposition": disposition, "sourcePath": review.source,
                        "stagingPath": review.staging, "outputPath": null, "issues": review.issues
                    }));
                }
            }
        } else if name == "original-actions" {
            let journal_dir = entry.path();
            let journal_lock =
                crate::output_commit::journal_io::LockedDirectory::open(&journal_dir)?;
            let journal = crate::original_journal::OriginalJournal::new(journal_dir.clone());
            let mut dismissed = HashSet::new();
            let mut parsed = HashMap::new();
            for record in std::fs::read_dir(&journal_dir)? {
                let record = record?;
                let filename = record.file_name();
                let filename = filename.to_str().ok_or_else(invalid_recovery)?;
                if let Some(id) = filename.strip_suffix(".dismissed") {
                    if uuid::Uuid::parse_str(id).is_err()
                        || bounded_read(&journal_lock, &record.path(), 128)? != b"dismissed"
                    {
                        return Err(invalid_recovery());
                    }
                    dismissed.insert(id.to_owned());
                    continue;
                }
                let id = filename
                    .strip_suffix(".json")
                    .ok_or_else(invalid_recovery)?;
                if uuid::Uuid::parse_str(id).is_err() || !reviews_seen.insert(id.to_owned()) {
                    return Err(invalid_recovery());
                }
                let _guard = journal_lock.read_locked(&record.path())?;
                let record = journal.read(id)?;
                let review = reviewed_original(&record)?;
                let key = crate::history_visibility::original_key(&record)?;
                parsed.insert(id.to_owned(), (key, review));
            }
            if dismissed.iter().any(|id| !parsed.contains_key(id)) {
                return Err(invalid_recovery());
            }
            inventory.original_reviews.extend(
                parsed
                    .into_iter()
                    .filter_map(|(id, review)| (!dismissed.contains(&id)).then_some(review)),
            );
        } else if name == "recycle-actions" {
            #[cfg(windows)]
            {
                inventory.recycle_reviews.extend(crate::recycle_review::enumerate(&entry.path())?
                    .into_iter()
                    .map(|record| serde_json::to_value(record).map_err(|_| invalid_recovery()))
                    .collect::<io::Result<Vec<_>>>()?);
            }
            #[cfg(not(windows))]
            return Err(invalid_recovery());
        } else if name == "move-actions" {
            let journal_dir = entry.path();
            let journal_lock =
                crate::output_commit::journal_io::LockedDirectory::open(&journal_dir)?;
            let mut guards = Vec::new();
            for record in std::fs::read_dir(&journal_dir)? {
                let record = record?;
                let filename = record.file_name();
                let filename = filename.to_str().ok_or_else(invalid_recovery)?;
                if !(filename.ends_with(".move-intent.json")
                    || filename.ends_with(".move-complete.json"))
                {
                    return Err(invalid_recovery());
                }
                guards.push(journal_lock.read_locked(&record.path())?);
            }
            for review in crate::move_review::enumerate(&journal_dir)? {
                if !review.issues.is_empty() || !reviews_seen.insert(review.id.clone()) {
                    return Err(invalid_recovery());
                }
                let intent = review.intent.ok_or_else(invalid_recovery)?;
                let key = crate::history_visibility::original_key((&intent, &review.completion))?;
                inventory.original_reviews.push((key, json!({"id":review.id,"fileId":review.id,"sourcePath":intent.source,"outputPath":intent.output,"destinationPath":intent.destination,"status":"blocked","reasons":["Move recovery requires verification."],"message":"Interrupted move requires review; no original action was resumed."})));
            }
        } else if matches!(name, "recovered-provenance" | "recovered-provenance-v1" | "recovered-provenance-fresh-v1" | "recovered-provenance-legacy-v1") {
            // Registry state is assessed separately by recovered_registry. These
            // app-owned entries are not conversion or recovery journal records.
        } else if name == "saved-for-later-v1" {
            // Independent queue storage, outside recovery and history cleanup.
        } else if name == "batch-admission-v1.lock" {
            // The admission lease may currently hold this lock exclusively.
        } else if crate::history_visibility::is_marker_name(name) {
            // Visibility markers never authorize recovery or removal.
        } else if name != "tauri-settings-v1.json" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "App data contains history or unrecognized records requiring review",
            ));
        }
    }
    inventory
        .archived_queues
        .sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    inventory
        .previous_results
        .retain(|(key, _)| !crate::history_visibility::hidden(&locked, directory, key));
    inventory.archived_queues.retain(|archive| {
        let key = crate::history_visibility::archive_key(archive["id"].as_str().unwrap_or(""));
        !crate::history_visibility::hidden(&locked, directory, &key)
    });
    Ok(inventory)
}

fn visible_original_reviews(
    directory: &Path,
    reviews: Vec<(String, Value)>,
) -> io::Result<Vec<Value>> {
    if reviews.is_empty() {
        return Ok(Vec::new());
    }
    let locked = crate::output_commit::journal_io::LockedDirectory::open(directory)?;
    Ok(reviews
        .into_iter()
        .filter_map(|(key, review)| {
            (!crate::history_visibility::hidden(&locked, directory, &key)).then_some(review)
        })
        .collect())
}

#[cfg(all(test, windows))]
mod provenance_inventory_test {
    // Explicitly opt in with the application's data directory; this test only
    // reads inventory and never resumes or mutates file actions.
    #[test]
    #[ignore = "requires an explicitly selected app-data directory"]
    fn inspect_selected_profile_inventory_read_only() {
        let root = std::path::PathBuf::from(std::env::var_os("JXL_READONLY_PROFILE").expect("select an app-data directory"));
        super::inventory_recovery(&root).expect("app-data inventory should load");
    }

    #[test]
    #[ignore = "requires an explicitly selected app-data directory"]
    fn bootstrap_selected_profile_read_only() {
        let root = std::path::PathBuf::from(std::env::var_os("JXL_READONLY_PROFILE").expect("select an app-data directory"));
        let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let encoder = project.join("bin").join("cjxl.exe");
        let service = super::SettingsService::new(root, encoder.to_string_lossy().into_owned(), 1).unwrap();
        let electron = super::electron_data_directory().unwrap();
        let result = super::build_bootstrap(&service, "0.2.18", false, &electron).expect("saved profile should bootstrap");
        assert!(result["settings"].is_object());
        assert!(result["info"].is_object());
    }

    #[test]
    fn startup_inventory_accepts_own_provenance_entries() {
        let root = std::env::temp_dir().join(format!("jxl-provenance-inventory-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("recovered-provenance")).unwrap();
        for name in ["recovered-provenance-v1", "recovered-provenance-fresh-v1", "recovered-provenance-legacy-v1"] {
            std::fs::write(root.join(name), b"retained").unwrap();
        }
        std::fs::create_dir(root.join("saved-for-later-v1")).unwrap();
        assert!(super::inventory_recovery(&root).is_ok());
        std::fs::remove_dir(root.join("saved-for-later-v1")).unwrap();
        for name in ["recovered-provenance-v1", "recovered-provenance-fresh-v1", "recovered-provenance-legacy-v1"] {
            std::fs::remove_file(root.join(name)).unwrap();
        }
        std::fs::remove_dir(root.join("recovered-provenance")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}

pub(crate) fn build_bootstrap(
    service: &SettingsService,
    version: &str,
    maximized: bool,
    _electron_directory: &Path,
) -> Result<Value, String> {
    let recovery = inventory_recovery(&service.directory).unwrap_or_else(|error| {
        eprintln!("[JXL] Startup recovery inventory failed: {error}");
        RecoveryInventory::default()
    });
    let settings = service.load().map_err(|error| {
        eprintln!("[JXL] Startup settings load failed: {error}");
        "Unable to read Tauri settings; existing settings were preserved.".to_owned()
    })?;
    let bundled_available = Path::new(&service.default_encoder).is_file();
    let encoder_exists = bundled_available && service.is_bundled(&settings);
    let mut info = json!({
        "title": "JXL Batch Convert", "version": version,
        "settingsPath": service.directory.join("tauri-settings-v1.json"),
        // Recovery is disabled until recovered-source restrictions survive restart.
        "recoveryAvailable": false,
        "encoderExists": encoder_exists, "cpu": crate::cpu_info::detect_cpu()
    });
    if bundled_available {
        info["bundledEncoderPath"] = service.default_encoder.clone().into();
    }
    #[cfg(all(windows, feature = "experimental-batch"))]
    {
        info["recoveryAvailable"] =
            crate::recovery_commands::recovery_policy_is_durable(&service.directory).into();
        info["recoveryRegistryState"] =
            crate::recovered_registry::migration_state(&service.directory).into();
    }
    let previous_results: Vec<Value> = recovery
        .previous_results
        .into_iter()
        .map(|(_, value)| value)
        .collect();
    let original_reviews = visible_original_reviews(&service.directory, recovery.original_reviews)
        .unwrap_or_default();
    let mut value = json!({ "info": info, "settings": settings, "window": {"maximized": maximized}, "originalReviews": original_reviews, "archivedQueues": recovery.archived_queues, "previousResults": previous_results, "recoveryEntries": recovery.entries, "recycleReviews": recovery.recycle_reviews });
    if let Some(counts) = recovery.counts {
        value["recoverableQueue"] = counts;
    }
    Ok(value)
}

fn electron_data_directory() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        let root =
            std::env::var_os("APPDATA").ok_or("Unable to locate existing Electron app data.")?;
        let path = PathBuf::from(root);
        if !path.is_absolute() {
            return Err("Unable to locate existing Electron app data.".into());
        }
        Ok(path.join("JXL Batch Convert"))
    }
    #[cfg(not(windows))]
    {
        Err("Electron app-data discovery is unsupported on this platform.".into())
    }
}

/// Full bootstrap must not silently hide pending queues or original actions.
#[tauri::command]
pub async fn bootstrap(
    window: WebviewWindow,
    app: AppHandle,
    service: State<'_, Arc<SettingsService>>,
    grants: State<'_, crate::encoder_grants::EncoderGrants>,
) -> Result<Value, String> {
    validate_window(&window)?;
    let maximized = window
        .is_maximized()
        .map_err(|_| "Unable to determine window state.")?;
    let version = app.package_info().version.to_string();
    let title = app
        .config()
        .product_name
        .clone()
        .unwrap_or_else(|| "JXL Batch Convert".to_owned());
    let electron_directory = electron_data_directory()?;
    let service = service.inner().clone();
    let grants = grants.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut result = build_bootstrap(&service, &version, maximized, &electron_directory)?;
        if result["info"]["encoderExists"] == false {
            let configured = Settings::parse(result["settings"].clone())
                .map_err(|_| "Invalid saved settings.")?;
            if matches!(
                crate::encoder_binding::resolve(
                    &configured,
                    Path::new(&service.default_encoder),
                    &grants
                ),
                Ok((_, Some(_)))
            ) {
                result["info"]["encoderExists"] = true.into();
            }
        }
        result["info"]["title"] = title.into();
        Ok(result)
    })
    .await
    .map_err(|_| "Unable to load application state.".to_owned())?
}

#[tauri::command]
pub async fn save_settings(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    settings: Value,
) -> Result<Settings, String> {
    validate_window(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.save(settings))
        .await
        .map_err(|_| "Unable to save settings.".to_owned())?
}

#[tauri::command]
pub async fn reset_settings(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
) -> Result<Settings, String> {
    validate_window(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.reset())
        .await
        .map_err(|_| "Unable to reset settings.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn directory() -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("jxl-settings-commands-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        path
    }
    #[test]
    fn defaults_save_and_reset_are_isolated_from_electron() {
        let dir = directory();
        fs::write(dir.join("settings.json"), b"electron").unwrap();
        let service = SettingsService::new(dir.clone(), "cjxl.exe".into(), 16).unwrap();
        let first = service.load().unwrap();
        let mut next = serde_json::to_value(&first).unwrap();
        next["effort"] = 5.into();
        assert_eq!(
            serde_json::to_value(service.save(next).unwrap()).unwrap()["effort"],
            5
        );
        assert_eq!(
            serde_json::to_value(service.reset().unwrap()).unwrap()["effort"],
            7
        );
        assert_eq!(fs::read(dir.join("settings.json")).unwrap(), b"electron");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn invalid_settings_do_not_replace_existing() {
        let dir = directory();
        let path = dir.join("tauri-settings-v1.json");
        fs::write(&path, b"malformed").unwrap();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        assert!(service
            .save(serde_json::to_value(service.defaults()).unwrap())
            .is_err());
        assert!(service.reset().is_err());
        assert_eq!(fs::read(path).unwrap(), b"malformed");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn oversize_settings_are_not_replaced() {
        let dir = directory();
        let path = dir.join("tauri-settings-v1.json");
        fs::write(&path, vec![b' '; MAX_SETTINGS_BYTES as usize + 1]).unwrap();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        assert!(service.load().is_err());
        assert!(service.reset().is_err());
        assert_eq!(fs::metadata(path).unwrap().len(), MAX_SETTINGS_BYTES + 1);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bootstrap_reports_version_cpu_and_existing_electron_data() {
        let dir = directory();
        let tauri_dir = dir.join("tauri");
        let electron_dir = dir.join("electron");
        fs::create_dir(&tauri_dir).unwrap();
        fs::create_dir(&electron_dir).unwrap();
        fs::write(electron_dir.join("settings.json"), b"preserve").unwrap();
        let service = SettingsService::new(tauri_dir, String::new(), 4).unwrap();
        let result = build_bootstrap(&service, "0.2.15", true, &electron_dir).unwrap();
        assert_eq!(result["info"]["version"], "0.2.15");
        assert!(result["info"]["cpu"]["logicalThreads"].as_u64().unwrap() >= 1);
        assert!(result["info"]["warning"].is_null());
        assert_eq!(result["window"]["maximized"], true);
        assert_eq!(
            fs::read(electron_dir.join("settings.json")).unwrap(),
            b"preserve"
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[cfg(all(windows, feature = "experimental-batch"))]
    #[test]
    fn bootstrap_loads_fresh_tauri_profile_with_provenance_registry() {
        let dir = directory();
        let profile = dir.join("fresh-profile");
        crate::recovered_registry::prepare_new_profile(&profile).unwrap();
        let service = SettingsService::new(profile, String::new(), 4).unwrap();
        let result = build_bootstrap(&service, "0.2.18", false, &dir.join("absent-electron")).unwrap();
        assert_eq!(result["info"]["version"], "0.2.18");
        assert_eq!(result["info"]["recoveryRegistryState"], "fresh");
        assert!(result["settings"].is_object());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bundled_choice_follows_installation_without_replacing_custom_paths() {
        let dir = directory();
        let old = dir.join("old").join("bin").join("cjxl.exe");
        let new = dir.join("new").join("bin").join("cjxl.exe");
        let before = SettingsService::new(dir.clone(), old.to_str().unwrap().into(), 4).unwrap();
        let after = SettingsService::new(dir.clone(), new.to_str().unwrap().into(), 4).unwrap();
        // Legacy absolute paths are ambiguous after a move, even with a bin/cjxl.exe suffix.
        before.store.save_new(&before.defaults()).unwrap();
        assert_eq!(after.load().unwrap().encoder_path(), old.to_str().unwrap());
        let mut legacy = serde_json::to_value(before.load().unwrap()).unwrap();
        legacy["effort"] = 5.into();
        let saved = before.save(legacy).unwrap();
        assert_eq!(saved.encoder_path(), old.to_str().unwrap());
        assert_eq!(before.store.load().unwrap().unwrap().encoder_path(), BUNDLED_ENCODER);
        let moved = after.load().unwrap();
        assert_eq!(moved.encoder_path(), new.to_str().unwrap());
        assert_eq!(serde_json::to_value(&moved).unwrap()["effort"], 5);
        let mut custom = serde_json::to_value(moved).unwrap();
        custom["cjxlPath"] = json!(old);
        after.save(custom.clone()).unwrap();
        custom["cjxlPath"] = BUNDLED_ENCODER.into();
        assert!(after.save(custom).is_err());
        assert_eq!(after.load().unwrap().encoder_path(), old.to_str().unwrap());
        assert_eq!(after.reset().unwrap().encoder_path(), new.to_str().unwrap());
        assert_eq!(before.load().unwrap().encoder_path(), old.to_str().unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_and_imported_settings_store_portable_bundled_choice() {
        for import in [false, true] {
            let dir = directory();
            let bundled = dir.join("cjxl.exe");
            let service = SettingsService::new(dir.clone(), bundled.to_str().unwrap().into(), 4).unwrap();
            if import {
                let candidate = Settings::defaults("external.exe", 4);
                let imported = service.import_candidate(&candidate).unwrap();
                assert_eq!(imported.encoder_path(), bundled.to_str().unwrap());
            } else {
                service.ensure_settings_file().unwrap();
            }
            assert_eq!(service.store.load().unwrap().unwrap().encoder_path(), BUNDLED_ENCODER);
            assert_eq!(service.load().unwrap().encoder_path(), bundled.to_str().unwrap());
            let result = build_bootstrap(&service, "test", false, &dir.join("absent")).unwrap();
            assert_eq!(result["info"]["encoderExists"], false);
            assert!(result["info"].get("bundledEncoderPath").is_none());
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn bootstrap_does_not_claim_custom_encoder_is_the_bundled_encoder() {
        let dir = directory();
        let bundled = dir.join("cjxl.exe");
        let custom = dir.join("custom.exe");
        let data = dir.join("data");
        fs::create_dir(&data).unwrap();
        fs::write(&bundled, b"bundled fixture").unwrap();
        fs::write(&custom, b"different fixture").unwrap();
        let service =
            SettingsService::new(data, bundled.to_string_lossy().into_owned(), 4).unwrap();
        let value =
            build_bootstrap(&service, "0.2.15", false, &dir.join("absent-electron")).unwrap();
        assert_eq!(value["info"]["encoderExists"], true);
        let mut settings = serde_json::to_value(service.defaults()).unwrap();
        settings["cjxlPath"] = custom.to_string_lossy().into_owned().into();
        service.save(settings).unwrap();
        let value =
            build_bootstrap(&service, "0.2.15", false, &dir.join("absent-electron")).unwrap();
        assert_eq!(value["info"]["encoderExists"], false);
        assert_eq!(value["info"]["bundledEncoderPath"], json!(bundled));
        assert_eq!(
            value["settings"]["cjxlPath"],
            custom.to_string_lossy().as_ref()
        );
        service.reset().unwrap();
        let value =
            build_bootstrap(&service, "0.2.15", false, &dir.join("absent-electron")).unwrap();
        assert_eq!(value["info"]["encoderExists"], true);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bootstrap_ignores_unreadable_old_records_without_removing_them() {
        let dir = directory();
        let electron_dir = dir.join("absent-electron");
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        for name in [
            "batch-queue.json",
            "batch-queue.json.archived-unreadable.json",
            "original-actions",
        ] {
            let path = dir.join(name);
            fs::write(&path, b"not read or removed").unwrap();
            assert!(build_bootstrap(&service, "0.2.15", false, &electron_dir).is_ok());
            assert_eq!(fs::read(&path).unwrap(), b"not read or removed");
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bootstrap_never_silently_replaces_invalid_settings() {
        let dir = directory();
        let path = dir.join("tauri-settings-v1.json");
        fs::write(&path, b"bad settings").unwrap();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        assert!(build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).is_err());
        assert_eq!(fs::read(path).unwrap(), b"bad settings");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bootstrap_accepts_the_settings_store_lock_file() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        service.reset().unwrap();
        assert!(build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bootstrap_inventories_batch_artifacts_without_resuming_or_removing_them() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let journal = dir.join("batch-journal");
        let scratch = dir.join("batch-scratch");
        fs::create_dir(&journal).unwrap();
        fs::create_dir(&scratch).unwrap();
        let empty = build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).unwrap();
        assert!(empty["recoveryEntries"].as_array().unwrap().is_empty());
        fs::write(journal.join("unknown.bin"), b"untrusted").unwrap();
        fs::write(journal.join("pending.json"), b"malformed or interrupted").unwrap();
        fs::create_dir(scratch.join("retained-work")).unwrap();
        fs::write(scratch.join("retained-work").join("original"), b"preserve").unwrap();
        let first = build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).unwrap();
        let second = build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).unwrap();
        let entries = first["recoveryEntries"].as_array().unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(first["recoveryEntries"], second["recoveryEntries"]);
        assert!(entries
            .iter()
            .all(|e| e["disposition"] == "artifactNeedsReview"));
        assert!(entries
            .iter()
            .any(|e| e["artifactKind"] == "Unknown journal entry"));
        assert_eq!(fs::read(journal.join("unknown.bin")).unwrap(), b"untrusted");
        assert_eq!(
            fs::read(scratch.join("retained-work").join("original")).unwrap(),
            b"preserve"
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bootstrap_preserves_non_directory_batch_artifact_root() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let path = dir.join("batch-journal");
        fs::write(&path, b"untrusted").unwrap();
        assert!(build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).is_ok());
        assert_eq!(fs::read(path).unwrap(), b"untrusted");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bootstrap_surfaces_pending_checkpoint_without_resuming_it() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let source = dir.join("pending.png");
        let queue = json!({"version":1,"settings":serde_json::to_value(service.defaults()).unwrap(),"files":[{"id":id,"path":source,"name":"pending.png","directory":dir,"extension":".png","size":10}],"states":{id.clone():"pending"},"modified":{id.clone():0}});
        let bytes = serde_json::to_vec(&queue).unwrap();
        fs::write(dir.join("batch-queue.json"), &bytes).unwrap();
        let result = build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).unwrap();
        assert_eq!(result["recoverableQueue"]["pending"], 1);
        assert_eq!(
            result["recoveryEntries"][0]["disposition"],
            "identityUnverified"
        );
        assert_eq!(fs::read(dir.join("batch-queue.json")).unwrap(), bytes);
        assert!(!source.exists());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn finished_checkpoint_remains_available_for_explicit_archive() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let source = dir.join("finished.png");
        let queue = json!({"version":1,"settings":serde_json::to_value(service.defaults()).unwrap(),"files":[{"id":id,"path":source,"name":"finished.png","directory":dir,"extension":".png","size":10}],"states":{id.clone():"succeeded"},"modified":{id.clone():0}});
        let bytes = serde_json::to_vec(&queue).unwrap();
        fs::write(dir.join("batch-queue.json"), &bytes).unwrap();
        let result = build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).unwrap();
        assert_eq!(result["recoverableQueue"]["finished"], 1);
        assert_eq!(fs::read(dir.join("batch-queue.json")).unwrap(), bytes);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bootstrap_surfaces_valid_archived_queue_without_modifying_it() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let archive = dir.join(format!(
            "batch-queue.json.archived-{}.json",
            uuid::Uuid::new_v4()
        ));
        let source = dir.join("pending.png");
        let queue = json!({"version":1,"settings":serde_json::to_value(service.defaults()).unwrap(),"files":[{"id":id,"path":source,"name":"pending.png","directory":dir,"extension":".png","size":10}],"states":{id.clone():"pending"},"modified":{id.clone():0}});
        let bytes = serde_json::to_vec(&queue).unwrap();
        fs::write(&archive, &bytes).unwrap();
        let result = build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).unwrap();
        assert_eq!(result["archivedQueues"][0]["files"][0]["state"], "pending");
        assert_eq!(
            result["archivedQueues"][0]["recoveryEntries"][0]["disposition"],
            "identityUnverified"
        );
        assert_eq!(fs::read(archive).unwrap(), bytes);
        assert!(!source.exists());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn corrupt_or_unrecognized_archive_does_not_block_bootstrap_and_is_preserved() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        for name in [
            format!("batch-queue.json.archived-{}.json", uuid::Uuid::new_v4()),
            "batch-queue.json.archived-not-a-uuid.json".into(),
        ] {
            let path = dir.join(name);
            fs::write(&path, b"malformed").unwrap();
            assert!(build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).is_ok());
            assert_eq!(fs::read(&path).unwrap(), b"malformed");
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn many_old_archives_do_not_block_bootstrap() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let bytes = serde_json::to_vec(&json!({"version":1,"settings":service.defaults(),"files":[],"states":{},"modified":{}})).unwrap();
        for _ in 0..35 {
            fs::write(dir.join(format!("batch-queue.json.archived-{}.json", uuid::Uuid::new_v4())), &bytes).unwrap();
        }
        let result = build_bootstrap(&service, "0.2.34", false, &dir.join("absent")).unwrap();
        assert!(result["archivedQueues"].as_array().unwrap().len() <= 32);
        assert_eq!(fs::read_dir(&dir).unwrap().filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().starts_with("batch-queue.json.archived-")).count(), 35);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bootstrap_surfaces_original_record_as_blocked_review() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let source = dir.join("source.png");
        let output = dir.join("out.jxl");
        let journal = crate::original_journal::OriginalJournal::new(dir.join("original-actions"));
        let record = json!({"id":id,"version":1,"fileId":id,"sourcePath":source,"outputPath":output,"message":"waiting","reasons":["protected"],"status":"pending","conversion":"committed","action":"move","phase":"action-intent"});
        journal.write(&record).unwrap();
        let result = build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).unwrap();
        assert_eq!(result["originalReviews"][0]["id"], id);
        assert_eq!(result["originalReviews"][0]["status"], "blocked");
        assert_eq!(journal.read(&id).unwrap(), record);
        assert!(!source.exists());
        fs::remove_dir_all(dir).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn bootstrap_surfaces_invalid_recycle_records_without_acting() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let journal = dir.join("recycle-actions");
        fs::create_dir(&journal).unwrap();
        let record = journal.join("recycle-not-a-uuid.json");
        fs::write(&record, b"malformed").unwrap();
        let batch = dir.join("batch-journal");
        fs::create_dir(&batch).unwrap();
        fs::write(batch.join("shell-recycle-bad.json"), b"malformed").unwrap();
        let result = build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).unwrap();
        assert_eq!(result["recycleReviews"].as_array().unwrap().len(), 2);
        assert_eq!(
            result["recycleReviews"][0]["disposition"],
            "invalid-needs-review"
        );
        assert_eq!(fs::read(record).unwrap(), b"malformed");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn malformed_old_journal_does_not_block_bootstrap_and_is_preserved() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let journal = dir.join("original-actions");
        fs::create_dir(&journal).unwrap();
        let record = journal.join(format!("{}.json", uuid::Uuid::new_v4()));
        fs::write(&record, b"malformed").unwrap();
        assert!(build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).is_ok());
        assert_eq!(fs::read(record).unwrap(), b"malformed");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bootstrap_respects_valid_dismissals_without_removing_records() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let journal = crate::original_journal::OriginalJournal::new(dir.join("original-actions"));
        let record = json!({"id":id,"version":1,"fileId":id,"sourcePath":dir.join("source.png"),"outputPath":dir.join("out.jxl"),"message":"waiting","reasons":["protected"],"status":"pending","conversion":"committed","action":"move","phase":"action-intent"});
        journal.write(&record).unwrap();
        journal.dismiss(std::slice::from_ref(&id)).unwrap();
        let result = build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).unwrap();
        assert!(result["originalReviews"].as_array().unwrap().is_empty());
        assert_eq!(journal.read(&id).unwrap(), record);
        fs::remove_dir_all(dir).unwrap();
    }
    #[cfg(all(windows, feature = "experimental-batch"))]
    #[test]
    fn original_review_dismissal_preserves_records_and_shows_updated_reviews() {
        let dir = directory();
        let images = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let source = images.join("source.png");
        let output = images.join("out.jxl");
        fs::write(&source, b"original").unwrap();
        fs::write(&output, b"output").unwrap();
        let journal = crate::original_journal::OriginalJournal::new(dir.join("original-actions"));
        let mut record = json!({"id":id,"version":1,"fileId":id,"sourcePath":source,"outputPath":output,"message":"waiting","reasons":["protected"],"status":"pending","conversion":"committed","action":"move","phase":"action-intent"});
        journal.write(&record).unwrap();
        let visible = || {
            build_bootstrap(&service, "0.2.19", false, &dir.join("absent")).unwrap()
                ["originalReviews"]
                .as_array()
                .unwrap()
                .len()
        };
        let unknown = uuid::Uuid::new_v4().to_string();
        assert!(hide_original_reviews(&dir, vec![id.clone(), unknown]).is_err());
        assert_eq!(visible(), 1);
        hide_original_reviews(&dir, vec![id.clone()]).unwrap();
        hide_original_reviews(&dir, vec![id.clone()]).unwrap();
        assert_eq!(visible(), 0);
        assert_eq!(journal.read(&id).unwrap(), record);
        assert_eq!(fs::read(source).unwrap(), b"original");
        assert_eq!(fs::read(output).unwrap(), b"output");
        record["message"] = "updated".into();
        journal.write(&record).unwrap();
        assert_eq!(visible(), 1);
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(images).unwrap();
    }
    #[test]
    fn bootstrap_surfaces_move_intent_without_acting() {
        let dir = directory();
        let service = SettingsService::new(dir.clone(), String::new(), 4).unwrap();
        let journal = dir.join("move-actions");
        fs::create_dir(&journal).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let source = dir.join("source.png");
        let identity = json!({"device":"1","inode":"2","size":10,"modified":"3","changed":"4","sha256":"a".repeat(64)});
        let record = json!({"version":1,"id":id,"source":source,"destination":dir.join("moved.png"),"output":dir.join("out.jxl"),"sourceIdentity":identity,"outputIdentity":identity,"phase":"intent"});
        let path = journal.join(format!("{id}.move-intent.json"));
        let bytes = serde_json::to_vec(&record).unwrap();
        fs::write(&path, &bytes).unwrap();
        let result = build_bootstrap(&service, "0.2.15", false, &dir.join("absent")).unwrap();
        assert_eq!(result["originalReviews"][0]["id"], id);
        assert_eq!(result["originalReviews"][0]["status"], "blocked");
        assert_eq!(fs::read(path).unwrap(), bytes);
        assert!(!source.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(all(windows, feature = "experimental-batch"))]
fn clear_history(
    window: &WebviewWindow,
    service: &SettingsService,
    coordinator: &crate::batch_coordinator::BatchCoordinator,
    archives: bool,
) -> Result<(), String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if !crate::batch_adapter::trusted_url(window.label(), &url) {
        return Err("Untrusted window.".into());
    }
    coordinator.background.cancel(None)?;
    let _gate = coordinator
        .lock_for_original_action()
        .map_err(|_| "Wait for the current batch to finish.")?;
    let _admission = crate::admission_lease::acquire(service.directory())
        .map_err(|_| "Another batch or recovery operation is active.")?;
    let inventory =
        inventory_recovery(service.directory()).map_err(|_| "Unable to inspect saved history.")?;
    let keys: Vec<String> = if archives {
        inventory
            .archived_queues
            .iter()
            .filter_map(|archive| archive["id"].as_str())
            .map(crate::history_visibility::archive_key)
            .collect()
    } else {
        inventory
            .previous_results
            .into_iter()
            .map(|(key, _)| key)
            .collect()
    };
    crate::history_visibility::hide(service.directory(), &keys)
        .map_err(|_| "Unable to save history visibility.".to_owned())
}

#[cfg(all(windows, feature = "experimental-batch"))]
#[tauri::command]
pub async fn clear_previous_results(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    adapter: State<'_, crate::batch_adapter::BatchAdapter>,
) -> Result<(), String> {
    let service = service.inner().clone();
    let (coordinator, _, _) = adapter.move_dependencies();
    tauri::async_runtime::spawn_blocking(move || clear_history(&window, &service, &coordinator, false))
        .await.map_err(|_| "Unable to clear saved history.")?
}

#[cfg(all(windows, feature = "experimental-batch"))]
#[tauri::command]
pub async fn clear_archived_queues(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    adapter: State<'_, crate::batch_adapter::BatchAdapter>,
) -> Result<(), String> {
    let service = service.inner().clone();
    let (coordinator, _, _) = adapter.move_dependencies();
    tauri::async_runtime::spawn_blocking(move || clear_history(&window, &service, &coordinator, true))
        .await.map_err(|_| "Unable to clear saved history.")?
}

#[cfg(all(windows, feature = "experimental-batch"))]
fn hide_original_reviews(directory: &Path, ids: Vec<String>) -> Result<(), String> {
    if ids.is_empty()
        || ids.len() > 500
        || ids.iter().any(|id| id.len() != 36 || uuid::Uuid::parse_str(id).is_err())
    {
        return Err("Invalid original review request.".into());
    }
    let inventory =
        inventory_recovery(directory).map_err(|_| "Unable to inspect original reviews.")?;
    let keys: HashMap<_, _> = inventory
        .original_reviews
        .into_iter()
        .filter_map(|(key, review)| Some((review["id"].as_str()?.to_owned(), key)))
        .collect();
    let requested = ids
        .into_iter()
        .map(|id| {
            keys.get(&id)
                .cloned()
                .or_else(|| crate::original_retry_store::interruption_key(&directory.join("batch-journal"), &id).ok())
                .ok_or("Original review is unavailable. Refresh recovery history.")
        })
        .collect::<Result<Vec<_>, _>>()?;
    crate::history_visibility::hide(directory, &requested)
        .map_err(|_| "Unable to save original review dismissal.".to_owned())
}

#[cfg(all(windows, feature = "experimental-batch"))]
#[tauri::command]
pub async fn dismiss_original_reviews(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    adapter: State<'_, crate::batch_adapter::BatchAdapter>,
    ids: Vec<String>,
) -> Result<(), String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if !crate::batch_adapter::trusted_url(window.label(), &url) {
        return Err("Untrusted window.".into());
    }
    let (coordinator, _, _) = adapter.move_dependencies();
    let directory = service.directory().to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let _gate = coordinator
            .lock_for_original_action()
            .map_err(|_| "Wait for the current batch to finish.")?;
        let _admission = crate::admission_lease::acquire(&directory)
            .map_err(|_| "Another batch or recovery operation is active.")?;
        hide_original_reviews(&directory, ids)
    })
    .await
    .map_err(|_| "Unable to save original review dismissal.".to_owned())?
}
