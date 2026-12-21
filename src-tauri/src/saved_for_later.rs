//! Entries come from selected catalog rows or successful native conversion
//! events paired with durable results. Neither operation changes originals.
pub(crate) mod manual;
mod storage;
use crate::{
    checkpoint::{Checkpoint, QueueState},
    drop_intake::{self, DropState, InputFile},
    output_commit::journal_io::LockedDirectory,
    per_file_settings::{Color, EncodingOverride, ExrSelection, IffAlpha, StoredChoices},
    source_identity::{same_verified_output, ReadPin, SourceIdentity},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use storage::Store;

#[derive(Serialize, Deserialize, PartialEq)]
struct Entry {
    id: String,
    path: PathBuf,
    relative: PathBuf,
    identity: SourceIdentity,
    choices: Option<StoredChoices>,
}
#[derive(Serialize)]
pub(crate) struct Summary {
    id: String,
    path: String,
    name: String,
    size: u64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Issue {
    file_id: String,
    path: String,
    message: &'static str,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Saved {
    entries: Vec<Summary>,
    saved_ids: Vec<String>,
    errors: Vec<Issue>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RestoredFile {
    #[serde(flatten)]
    file: InputFile,
    #[serde(skip_serializing_if = "Option::is_none")]
    color_interpretation: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    encoding_overrides: Option<EncodingOverride>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exr_selection: Option<ExrSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    iff_alpha: Option<IffAlpha>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reviewed_source_identity: Option<SourceIdentity>,
}
#[derive(Serialize)]
struct Intake {
    files: Vec<RestoredFile>,
    errors: Vec<Issue>,
    cancelled: bool,
}
#[derive(Serialize)]
pub(crate) struct Restored {
    entries: Vec<Summary>,
    intake: Intake,
}

fn key(path: &Path) -> String {
    drop_intake::display_path(path).to_lowercase()
}

pub(crate) fn check_ids(ids: &[String], allow_empty: bool) -> Result<HashSet<&str>, String> {
    if ids.len() > 10_000 || (!allow_empty && ids.is_empty()) {
        return Err("Invalid saved file selection.".into());
    }
    let mut selected = HashSet::new();
    for id in ids {
        if !uuid::Uuid::parse_str(id).is_ok_and(|value| value.to_string() == *id)
            || !selected.insert(id.as_str())
        {
            return Err("Invalid or duplicate file identifier.".into());
        }
    }
    Ok(selected)
}

impl Store {
    fn load(root: &Path) -> Result<Self, String> {
        Self::open(root).map_err(|_| {
            "Could not read Saved for later. The saved list was left untouched.".into()
        })
    }
    fn summaries(&self) -> Vec<Summary> {
        self.entries
            .iter()
            .map(|item| Summary {
                id: item.id.clone(),
                path: drop_intake::display_path(&item.path),
                name: item
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                size: item.identity.size,
            })
            .collect()
    }
    fn require(&self, ids: &HashSet<&str>) -> Result<(), String> {
        if self
            .entries
            .iter()
            .filter(|entry| ids.contains(entry.id.as_str()))
            .count()
            != ids.len()
        {
            return Err("Saved for later changed. Refresh the list and try again.".into());
        }
        Ok(())
    }
}

pub(crate) fn list(root: &Path) -> Result<Vec<Summary>, String> {
    Ok(Store::load(root)?.summaries())
}

pub(crate) fn forget(root: &Path, ids: Vec<String>) -> Result<Vec<Summary>, String> {
    let selected = check_ids(&ids, false)?;
    let mut store = Store::load(root)?;
    store.require(&selected)?;
    store
        .entries
        .retain(|item| !selected.contains(item.id.as_str()));
    store.commit()?;
    Ok(store.summaries())
}

fn checkpoint(root: &Path) -> Result<Checkpoint, String> {
    let load = || -> std::io::Result<Checkpoint> {
        let dir = LockedDirectory::open(root)?;
        let bytes = storage::read_bounded(&dir, &root.join("batch-queue.json"))?;
        let data: Checkpoint = serde_json::from_slice(&bytes)?;
        data.validate()?;
        Ok(data)
    };
    load().map_err(|_| "Could not verify the completed batch. No entries were removed.".into())
}

pub(crate) fn save(
    root: &Path,
    catalog: &DropState,
    ids: Vec<String>,
    sources: HashMap<String, PathBuf>,
) -> Result<Saved, String> {
    let selected = check_ids(&ids, false)?;
    let data = checkpoint(root)?;
    let mut added = Vec::new();
    let invalid = "The completed batch changed. No entries were removed.";
    for file in &data.files {
        let id = file["id"].as_str().ok_or(invalid)?;
        if !selected.contains(id) {
            continue;
        }
        let source = sources.get(id).ok_or(invalid)?;
        if data.states.get(id) != Some(&QueueState::Succeeded)
            || data
                .results
                .get(id)
                .is_none_or(|value| value["status"] != "success")
            || source.to_str() != file["path"].as_str()
            || !crate::input_validation::is_supported(source)
        {
            return Err(invalid.into());
        }
        let identity: SourceIdentity =
            serde_json::from_value(data.identities.get(id).ok_or(invalid)?.clone())
                .map_err(|_| invalid)?;
        let choices = file
            .get("reviewedChoices")
            .map(|value| {
                StoredChoices::parse(
                    value,
                    id,
                    source
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .unwrap_or(""),
                )
            })
            .transpose()?;
        if choices
            .as_ref()
            .is_some_and(|c| c.reviewed_identity.as_ref() != Some(&identity))
        {
            return Err(invalid.into());
        }
        let (path, relative, moved_identity) = catalog.saved_location(id, source)?;
        let mut item = Entry {
            id: uuid::Uuid::new_v4().to_string(),
            path: source.clone(),
            relative,
            identity,
            choices,
        };
        if let Some(moved) = moved_identity {
            item.relocate(&path, &moved)?;
        }
        added.push(item);
    }
    if added.len() != ids.len() {
        return Err(invalid.into());
    }
    merge(root, added, ids, vec![])
}

fn merge(
    root: &Path,
    mut added: Vec<Entry>,
    ids: Vec<String>,
    errors: Vec<Issue>,
) -> Result<Saved, String> {
    let mut store = Store::load(root)?;
    let paths: HashSet<_> = added.iter().map(|entry| key(&entry.path)).collect();
    if paths.len() != added.len() {
        return Err("Duplicate source paths cannot be saved.".into());
    }
    let previous: HashMap<_, _> = store
        .entries
        .iter()
        .map(|entry| (key(&entry.path), entry))
        .collect();
    for item in &mut added {
        if let Some(old) = previous.get(&key(&item.path)) {
            if old.identity == item.identity {
                item.id = old.id.clone();
            }
        }
    }
    // The renderer may confirm a native completion or replay it after reload.
    // Avoid replacing the durable list a second time for an identical request.
    if added
        .iter()
        .any(|item| previous.get(&key(&item.path)).copied() != Some(item))
    {
        store
            .entries
            .retain(|item| !paths.contains(&key(&item.path)));
        store.entries.extend(added);
        store.commit()?;
    }
    Ok(Saved {
        entries: store.summaries(),
        saved_ids: ids,
        errors,
    })
}

impl Entry {
    fn relocate(&mut self, path: &Path, identity: &SourceIdentity) -> Result<(), String> {
        if !same_verified_output(&self.identity, identity) {
            return Err("Moved original changed.".into());
        }
        self.path = path.to_owned();
        self.relative.clear();
        self.identity = identity.clone();
        if let Some(choices) = &mut self.choices {
            choices.reviewed_identity = Some(identity.clone());
        }
        Ok(())
    }
    fn verify(&self) -> Result<ReadPin, &'static str> {
        let unavailable =
            "Original unavailable. Check its location or restore it from your backup.";
        let cancel = AtomicBool::new(false);
        if !crate::input_validation::is_supported(&self.path) {
            return Err("Unsupported source format.");
        }
        crate::input_validation::check_path_components(&self.path).map_err(|_| unavailable)?;
        ReadPin::open_expected(&self.path, &self.identity, &cancel).map_err(|error| {
            match error.kind() {
                std::io::ErrorKind::InvalidData | std::io::ErrorKind::WouldBlock => {
                    "Original changed since conversion. Add it manually to review it again."
                }
                _ => unavailable,
            }
        })
    }
}

/// Called only after the guarded move has verified its destination. The
/// admission lease serializes this with save and restore across app instances.
pub(crate) fn moved(
    root: &Path,
    source: &Path,
    destination: &Path,
    identity: &SourceIdentity,
) -> Result<(), String> {
    if !root
        .join(storage::DIRECTORY)
        .join("entries")
        .try_exists()
        .map_err(|_| "Saved list is unavailable.")?
    {
        return Ok(());
    }
    let mut store = Store::load(root)?;
    let Some(item) = store
        .entries
        .iter_mut()
        .find(|item| item.path == source && same_verified_output(&item.identity, identity))
    else {
        return Ok(());
    };
    item.relocate(destination, identity)?;
    store.commit()
}

pub(crate) fn restore(
    root: &Path,
    catalog: &DropState,
    ids: Vec<String>,
    active_ids: Vec<String>,
) -> Result<Restored, String> {
    restore_with_hook(root, catalog, ids, active_ids, || {})
}

fn restore_with_hook(
    root: &Path,
    catalog: &DropState,
    ids: Vec<String>,
    active_ids: Vec<String>,
    before_commit: impl FnOnce(),
) -> Result<Restored, String> {
    let selected = check_ids(&ids, false)?;
    check_ids(&active_ids, true)?;
    let mut occupied = HashSet::new();
    for id in &active_ids {
        occupied.insert(key(&catalog.resolve_id(id)?));
    }
    let mut store = Store::load(root)?;
    store.require(&selected)?;
    let mut pins = Vec::new();
    let mut accepted = Vec::new();
    let mut restored = HashSet::new();
    let mut errors = Vec::new();
    let mut discovery = crate::catalog::IntakeResult::default();
    for entry in store
        .entries
        .iter()
        .filter(|item| selected.contains(item.id.as_str()))
    {
        let path_key = key(&entry.path);
        let result = if occupied.contains(&path_key) {
            Err("Already in the active queue.")
        } else if occupied.len() >= 10_000 {
            Err("The active queue is full.")
        } else {
            entry.verify()
        };
        match result {
            Ok(pin) => pins.push(pin),
            Err(message) => {
                errors.push(Issue {
                    file_id: entry.id.clone(),
                    path: drop_intake::display_path(&entry.path),
                    message,
                });
                continue;
            }
        }
        occupied.insert(path_key);
        discovery.files.push(crate::catalog::SourceFile {
            path: entry.path.clone(),
            relative_directory: entry.relative.clone(),
            size: entry.identity.size,
        });
        accepted.push(entry.choices.clone());
        restored.insert(entry.id.clone());
    }
    // Hold the file and all ancestors until registration finishes. A failed
    // recheck or store replacement leaves the catalog and saved list intact.
    before_commit();
    let cancel = AtomicBool::new(false);
    for pin in &pins {
        pin.assert_unchanged(&cancel)
            .map_err(|_| "An original changed during restore. The saved list was kept.")?;
    }
    let intake = drop_intake::build_result_after(discovery, catalog, || {
        if !restored.is_empty() {
            store.entries.retain(|entry| !restored.contains(&entry.id));
            store.commit()?;
        }
        Ok(())
    })?;
    drop(pins);
    let files = intake
        .files
        .into_iter()
        .zip(accepted)
        .map(|(file, entry)| {
            let c = entry.as_ref();
            RestoredFile {
                file,
                color_interpretation: c.and_then(|v| v.color.clone()),
                encoding_overrides: c.and_then(|v| v.encoding.clone()),
                exr_selection: c.and_then(|v| v.selection.clone()),
                iff_alpha: c.and_then(|v| v.iff_alpha.clone()),
                reviewed_source_identity: c.and_then(|v| v.reviewed_identity.clone()),
            }
        })
        .collect();
    Ok(Restored {
        entries: store.summaries(),
        intake: Intake {
            files,
            errors,
            cancelled: false,
        },
    })
}

#[cfg(test)]
mod tests;
