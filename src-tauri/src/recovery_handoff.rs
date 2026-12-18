//! Private preparation and explicit catalog handoff for a saved checkpoint.
//! No conversion, settings changes, original actions, or checkpoint mutation.
use crate::{
    checkpoint::{Checkpoint, QueueState},
    drop_intake::{DropState, RecoveredCatalogEntry},
    output_commit::journal_io::LockedDirectory,
    queue_recovery::{self, Disposition, Observation},
    source_identity::{SourceIdentity, SourceSnapshot},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_CHECKPOINT: u64 = 64 * 1024 * 1024;
const MAX_SOURCE: u64 = 512 * 1024 * 1024;
const MAX_TOTAL: u64 = 4 * 1024 * 1024 * 1024;

/// Caller holds the shared batch/action gate. The checkpoint read handle is
/// retained until the atomic catalog handoff has finished.
#[cfg(test)]
pub fn recover(
    root: &Path,
    catalog: &DropState,
    interrupted: bool,
    excluded: &HashSet<String>,
    cancel: &AtomicBool,
) -> io::Result<Value> {
    recover_with_budget(
        root,
        catalog,
        interrupted,
        excluded,
        cancel,
        MAX_TOTAL,
        false,
    )
}
pub(crate) fn recover_durable(
    root: &Path,
    catalog: &DropState,
    interrupted: bool,
    excluded: &HashSet<String>,
    cancel: &AtomicBool,
) -> io::Result<Value> {
    recover_with_budget(
        root,
        catalog,
        interrupted,
        excluded,
        cancel,
        MAX_TOTAL,
        true,
    )
}
fn recover_with_budget(
    root: &Path,
    catalog: &DropState,
    interrupted: bool,
    excluded: &HashSet<String>,
    cancel: &AtomicBool,
    max_total: u64,
    durable: bool,
) -> io::Result<Value> {
    let guard = LockedDirectory::open(root)?;
    let path = root.join("batch-queue.json");
    if fs::metadata(&path)?.len() > MAX_CHECKPOINT {
        return Err(io::Error::other("Checkpoint exceeds limit"));
    }
    let snapshot = SourceSnapshot::capture(&path, cancel)?;
    let mut checkpoint_file = guard.read_locked(&path)?;
    let mut bytes = Vec::new();
    (&mut checkpoint_file)
        .take(MAX_CHECKPOINT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_CHECKPOINT {
        return Err(io::Error::other("Checkpoint exceeds limit"));
    }
    recover_bytes(
        root,
        catalog,
        interrupted,
        excluded,
        cancel,
        max_total,
        durable,
        &bytes,
        || snapshot.assert_unchanged(cancel),
    )
}

/// The caller retains the archive's identity pin until the catalog handoff ends.
pub(crate) fn recover_archived_durable(
    root: &Path,
    catalog: &DropState,
    interrupted: bool,
    excluded: &HashSet<String>,
    cancel: &AtomicBool,
    archive: &crate::recovery_archive_selection::SelectedArchive,
) -> io::Result<Value> {
    let bytes = archive.verified_bytes(cancel)?;
    recover_bytes(
        root,
        catalog,
        interrupted,
        excluded,
        cancel,
        MAX_TOTAL,
        true,
        bytes,
        || archive.verified_bytes(cancel).map(|_| ()),
    )
}

fn recover_bytes(
    root: &Path,
    catalog: &DropState,
    interrupted: bool,
    excluded: &HashSet<String>,
    cancel: &AtomicBool,
    max_total: u64,
    durable: bool,
    bytes: &[u8],
    verify_checkpoint: impl Fn() -> io::Result<()>,
) -> io::Result<Value> {
    let assessment = queue_recovery::assess(&bytes, &HashMap::new())?;
    let saved: Checkpoint = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    verify_checkpoint()?;
    let file_map: HashMap<_, _> = saved
        .files
        .iter()
        .filter_map(|f| Some((f.get("id")?.as_str()?.to_owned(), f)))
        .collect();
    let mut accepted = Vec::new();
    let mut observations = HashMap::new();
    let mut errors = Vec::new();
    let mut budget = 0u64;
    for entry in &assessment.entries {
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Recovery cancelled",
            ));
        }
        if excluded.contains(&entry.id) {
            continue;
        }
        if !matches!(entry.state, QueueState::Pending)
            && !(interrupted && matches!(entry.state, QueueState::Active))
            && !(matches!(entry.state, QueueState::Failed) && entry.review_issue.is_some())
        {
            continue;
        }
        let file = file_map
            .get(&entry.id)
            .ok_or_else(|| io::Error::other("Missing checkpoint entry"))?;
        let source = PathBuf::from(&entry.path);
        let mut deferred = false;
        let outcome = (|| -> io::Result<(SourceIdentity, PathBuf)> {
            let recorded = saved
                .identities
                .get(&entry.id)
                .and_then(Value::as_object)
                .filter(|o| o.len() == 6)
                .ok_or_else(|| io::Error::other("Saved source has no complete content identity"))?;
            let identity: SourceIdentity = serde_json::from_value(Value::Object(recorded.clone()))
                .map_err(io::Error::other)?;
            if identity.size > MAX_SOURCE {
                return Err(io::Error::other(
                    "Source exceeds recovery verification limit",
                ));
            }
            crate::input_validation::check_path_components(&source)?;
            if !crate::input_validation::is_supported(&source) {
                return Err(io::Error::other("Unsupported source format"));
            }
            if fs::metadata(&source)?.len() != identity.size {
                return Err(io::Error::other("Source changed since the checkpoint"));
            }
            budget = match budget
                .checked_add(identity.size)
                .filter(|n| *n <= max_total)
            {
                Some(value) => value,
                None => {
                    deferred = true;
                    return Err(io::Error::other(
                        "Verification deferred; recover again to continue",
                    ));
                }
            };
            let observed = SourceSnapshot::capture(&source, cancel)?;
            if observed.identity != identity {
                return Err(io::Error::other("Source changed since the checkpoint"));
            }
            observed.assert_unchanged(cancel)?;
            let relative = PathBuf::from(
                file.get("relativeDirectory")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
            );
            if relative.is_absolute()
                || relative
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
            {
                return Err(io::Error::other("Invalid saved relative directory"));
            }
            Ok((identity, relative))
        })();
        match outcome {
            Ok((identity, relative)) => {
                observations.insert(
                    entry.id.clone(),
                    Observation {
                        path: entry.path.clone(),
                        identity: identity.clone(),
                    },
                );
                accepted.push((entry.id.clone(), source, relative, identity));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Err(error),
            Err(error) => errors.push(json!({"fileId":entry.id,"path":entry.path,"message":error.to_string(),"deferred":deferred})),
        }
    }
    let checked = queue_recovery::assess(&bytes, &observations)?;
    let checked_map: HashMap<_, _> = checked
        .entries
        .into_iter()
        .map(|e| (e.id.clone(), e))
        .collect();
    let mut catalog_entries = Vec::new();
    let mut files = Vec::new();
    let mut needs_review = Vec::new();
    for (id, source, relative, identity) in accepted {
        let entry = checked_map
            .get(&id)
            .ok_or_else(|| io::Error::other("Recovery assessment changed"))?;
        if !matches!(
            entry.disposition,
            Disposition::PendingNeedsApproval
                | Disposition::InterruptedNeedsApproval
                | Disposition::SourceNeedsReview
        ) {
            errors.push(json!({"fileId":entry.id,"path":entry.path,"message":"Source or reviewed choices changed; review it again"}));
            continue;
        }
        let name = source
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(|| io::Error::other("Invalid source name"))?;
        let directory = source
            .parent()
            .and_then(Path::to_str)
            .ok_or_else(|| io::Error::other("Invalid source directory"))?;
        let extension = source
            .extension()
            .and_then(|v| v.to_str())
            .map(|v| format!(".{v}"))
            .unwrap_or_default();
        let mut value = json!({"id":id,"path":entry.path,"name":name,"directory":directory,"extension":extension,"size":identity.size,"relativeDirectory":relative});
        if let Some(choices) = &entry.reviewed_choices {
            let target = value.as_object_mut().unwrap();
            if let Some(v) = &choices.color {
                target.insert(
                    "colorInterpretation".into(),
                    serde_json::to_value(v).map_err(io::Error::other)?,
                );
            }
            if let Some(v) = &choices.encoding {
                target.insert(
                    "encodingOverrides".into(),
                    serde_json::to_value(v).map_err(io::Error::other)?,
                );
            }
            if let Some(v) = &choices.selection {
                target.insert(
                    "exrSelection".into(),
                    serde_json::to_value(v).map_err(io::Error::other)?,
                );
            }
            if let Some(v) = &choices.iff_alpha {
                target.insert(
                    "iffAlpha".into(),
                    serde_json::to_value(v).map_err(io::Error::other)?,
                );
            }
            if let Some(v) = &choices.reviewed_identity {
                target.insert(
                    "reviewedSourceIdentity".into(),
                    serde_json::to_value(v).map_err(io::Error::other)?,
                );
            }
        }
        match catalog.resolve_bound(&id) {
            Ok((existing, Some(bound)))
                if existing == source
                    && bound == identity
                    && catalog
                        .resolve_queue_entry(&id)
                        .is_ok_and(|(_, saved_relative)| saved_relative == relative) =>
            {
                ()
            }
            Ok(_) => {
                errors.push(json!({"fileId":entry.id,"path":entry.path,"message":"Recovered ID conflicts with the current file catalog"}));
                continue;
            }
            Err(_) => catalog_entries.push(RecoveredCatalogEntry {
                id: id.clone(),
                path: source,
                relative,
                identity: serde_json::to_value(identity).map_err(io::Error::other)?,
            }),
        }
        if let Some(issue) = &entry.review_issue {
            needs_review.push(json!({"fileId":id,"reviewIssue":issue,"message":"Source review is still required"}));
        }
        files.push(value);
    }
    verify_checkpoint()?;
    if !catalog_entries.is_empty() {
        if durable {
            for entry in &catalog_entries {
                let identity: SourceIdentity =
                    serde_json::from_value(entry.identity.clone()).map_err(io::Error::other)?;
                crate::recovered_registry::append(root, &identity)?;
            }
        }
        verify_checkpoint()?;
        catalog
            .register_recovered_batch(&catalog_entries, cancel)
            .map_err(io::Error::other)?;
    }
    Ok(
        json!({"intake":{"files":files,"errors":errors,"cancelled":false},"needsReview":needs_review}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archived_handoff_retains_archive_and_records_recovered_identity() {
        let parent =
            std::env::temp_dir().join(format!("jxl-archive-handoff-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&parent).unwrap();
        let root = parent.join("profile");
        assert!(crate::recovered_registry::prepare_new_profile(&root).unwrap());
        let source = root.join("original.png");
        let changed = root.join("changed.png");
        fs::write(&source, b"owned source").unwrap();
        fs::write(&changed, b"before").unwrap();
        let cancel = AtomicBool::new(false);
        let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let file_id = uuid::Uuid::new_v4().to_string();
        let changed_id = uuid::Uuid::new_v4().to_string();
        let changed_identity = SourceSnapshot::capture(&changed, &cancel).unwrap().identity;
        let archive_id = uuid::Uuid::new_v4().to_string();
        let archive_path = root.join(format!("batch-queue.json.archived-{archive_id}.json"));
        let bytes = serde_json::to_vec(&json!({"version":1,"settings":crate::settings::Settings::defaults("",4),"files":[{"id":file_id,"path":source,"name":"original.png","directory":root,"extension":".png","size":identity.size},{"id":changed_id,"path":changed,"name":"changed.png","directory":root,"extension":".png","size":changed_identity.size}],"states":{file_id.clone():"pending",changed_id.clone():"pending"},"modified":{file_id.clone():0,changed_id.clone():0},"identities":{file_id.clone():identity,changed_id.clone():changed_identity}})).unwrap();
        fs::write(&archive_path, &bytes).unwrap();
        fs::write(&changed, b"after change").unwrap();
        let archive = crate::recovery_archive_selection::SelectedArchive::open(
            &root,
            &archive_id,
            None,
            &cancel,
        )
        .unwrap();
        let catalog = DropState::default();
        let result =
            recover_archived_durable(&root, &catalog, false, &HashSet::new(), &cancel, &archive)
                .unwrap();
        assert_eq!(result["intake"]["files"].as_array().unwrap().len(), 1);
        assert_eq!(result["intake"]["errors"].as_array().unwrap().len(), 1);
        assert!(catalog.resolve_bound(&changed_id).is_err());
        assert_eq!(fs::read(&archive_path).unwrap(), bytes);
        assert!(catalog.resolve_bound(&file_id).unwrap().1.is_some());
        assert_eq!(
            crate::recovered_registry::load(&root)
                .unwrap()
                .get(&(identity.device.clone(), identity.inode.clone())),
            Some(&identity)
        );
        drop(archive);
        let (_, history, fresh) = crate::recovered_registry::acquire_batch_lease(&root).unwrap();
        assert!(fresh);
        assert_eq!(
            history.get(&(identity.device.clone(), identity.inode.clone())),
            Some(&identity)
        );
        fs::remove_dir_all(parent).unwrap();
    }
    #[test]
    fn partial_recovery_preserves_checkpoint_and_catalog_binding() {
        let parent =
            std::env::temp_dir().join(format!("jxl-recovery-handoff-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&parent).unwrap();
        let root = parent.join("profile");
        assert!(crate::recovered_registry::prepare_new_profile(&root).unwrap());
        let cancel = AtomicBool::new(false);
        let paths: Vec<_> = ["good.png", "changed.png", "legacy.png"]
            .into_iter()
            .map(|n| root.join(n))
            .collect();
        for path in &paths {
            fs::write(path, b"owned original").unwrap();
        }
        let ids: Vec<_> = (0..3).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        let mut files = Vec::new();
        let mut states = serde_json::Map::new();
        let mut modified = serde_json::Map::new();
        let mut identities = serde_json::Map::new();
        for (id, path) in ids.iter().zip(&paths) {
            let identity = SourceSnapshot::capture(path, &cancel).unwrap().identity;
            files.push(json!({"id":id,"path":path,"name":path.file_name().unwrap().to_str().unwrap(),"directory":root,"extension":".png","size":identity.size}));
            states.insert(id.clone(), json!("pending"));
            modified.insert(id.clone(), json!(0));
            identities.insert(id.clone(), serde_json::to_value(identity).unwrap());
        }
        identities
            .get_mut(&ids[2])
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("sha256");
        fs::write(&paths[1], b"changed later").unwrap();
        let bytes = serde_json::to_vec(&json!({"version":1,"settings":crate::settings::Settings::defaults("",4),"files":files,"states":states,"modified":modified,"identities":identities})).unwrap();
        fs::write(root.join("batch-queue.json"), &bytes).unwrap();
        let catalog = DropState::default();
        let result = recover_durable(&root, &catalog, false, &HashSet::new(), &cancel).unwrap();
        assert_eq!(result["intake"]["files"].as_array().unwrap().len(), 1);
        assert_eq!(result["intake"]["errors"].as_array().unwrap().len(), 2);
        assert!(catalog.resolve_bound(&ids[0]).unwrap().1.is_some());
        let persisted = crate::recovered_registry::load(&root).unwrap();
        let key = crate::source_identity::catalog_identity_key(&paths[0]).unwrap();
        assert_eq!(
            persisted.get(&key),
            catalog.resolve_bound(&ids[0]).unwrap().1.as_ref()
        );
        assert!(catalog.resolve_bound(&ids[1]).is_err());
        assert_eq!(fs::read(root.join("batch-queue.json")).unwrap(), bytes);
        assert_eq!(fs::read(&paths[0]).unwrap(), b"owned original");
        assert_eq!(
            recover(&root, &catalog, false, &HashSet::new(), &cancel).unwrap()["intake"]["files"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn catalog_conflict_and_cancellation_never_partially_register() {
        let root =
            std::env::temp_dir().join(format!("jxl-recovery-conflict-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let paths = [root.join("first.png"), root.join("second.png")];
        for path in &paths {
            fs::write(path, b"unchanged").unwrap();
        }
        let ids = [
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
        ];
        let cancel = AtomicBool::new(false);
        let mut files = Vec::new();
        let mut states = serde_json::Map::new();
        let mut modified = serde_json::Map::new();
        let mut identities = serde_json::Map::new();
        for (id, path) in ids.iter().zip(&paths) {
            let identity = SourceSnapshot::capture(path, &cancel).unwrap().identity;
            files.push(json!({"id":id,"path":path,"name":path.file_name().unwrap().to_str().unwrap(),"directory":root,"extension":".png","size":identity.size}));
            states.insert(id.clone(), json!("pending"));
            modified.insert(id.clone(), json!(0));
            identities.insert(id.clone(), serde_json::to_value(identity).unwrap());
        }
        let bytes = serde_json::to_vec(&json!({"version":1,"settings":crate::settings::Settings::defaults("",4),"files":files,"states":states,"modified":modified,"identities":identities})).unwrap();
        fs::write(root.join("batch-queue.json"), &bytes).unwrap();
        let catalog = DropState::default();
        crate::drop_intake::build_result(
            crate::catalog::discover(&[paths[1].clone()], &[]),
            &catalog,
        )
        .unwrap();
        assert!(recover(&root, &catalog, false, &HashSet::new(), &cancel).is_err());
        assert!(catalog.resolve_bound(&ids[0]).is_err());
        assert!(catalog.resolve_bound(&ids[1]).is_err());
        assert_eq!(fs::read(root.join("batch-queue.json")).unwrap(), bytes);
        cancel.store(true, Ordering::Release);
        assert!(recover(&root, &catalog, false, &HashSet::new(), &cancel).is_err());
        assert_eq!(fs::read(root.join("batch-queue.json")).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn interrupted_files_require_explicit_opt_in_and_keep_reviewed_choices() {
        let root =
            std::env::temp_dir().join(format!("jxl-recovery-active-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let path = root.join("source.iff");
        fs::write(&path, b"owned source").unwrap();
        let cancel = AtomicBool::new(false);
        let identity = SourceSnapshot::capture(&path, &cancel).unwrap().identity;
        let id = uuid::Uuid::new_v4().to_string();
        let bytes = serde_json::to_vec(&json!({"version":1,"settings":crate::settings::Settings::defaults("",4),"files":[{"id":id,"path":path,"name":"source.iff","directory":root,"extension":".iff","size":identity.size,"reviewedChoices":{"version":1,"color":"srgb","encoding":{"distance":0.5,"effort":5},"iffAlpha":"straight","reviewedIdentity":identity}}],"states":{id.clone():"active"},"modified":{id.clone():0},"identities":{id.clone():identity}})).unwrap();
        fs::write(root.join("batch-queue.json"), &bytes).unwrap();
        let catalog = DropState::default();
        assert!(
            recover(&root, &catalog, false, &HashSet::new(), &cancel).unwrap()["intake"]["files"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let result = recover(&root, &catalog, true, &HashSet::new(), &cancel).unwrap();
        let file = &result["intake"]["files"][0];
        assert_eq!(file["colorInterpretation"], "srgb");
        assert_eq!(file["encodingOverrides"]["effort"], 5);
        assert_eq!(file["iffAlpha"], "straight");
        assert_eq!(fs::read(root.join("batch-queue.json")).unwrap(), bytes);
        let excluded = [id.clone()].into_iter().collect();
        assert!(
            recover(&root, &catalog, true, &excluded, &cancel).unwrap()["intake"]["files"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn excluded_failed_attempts_allow_budgeted_forward_progress() {
        let root =
            std::env::temp_dir().join(format!("jxl-recovery-budget-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let cancel = AtomicBool::new(false);
        let paths = [root.join("bad.png"), root.join("good.png")];
        let ids = [
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
        ];
        for path in &paths {
            fs::write(path, b"AAAAAAAA").unwrap();
        }
        let mut files = Vec::new();
        let mut states = serde_json::Map::new();
        let mut modified = serde_json::Map::new();
        let mut identities = serde_json::Map::new();
        for (id, path) in ids.iter().zip(&paths) {
            let identity = SourceSnapshot::capture(path, &cancel).unwrap().identity;
            files.push(json!({"id":id,"path":path,"name":path.file_name().unwrap().to_str().unwrap(),"directory":root,"extension":".png","size":identity.size}));
            states.insert(id.clone(), json!("pending"));
            modified.insert(id.clone(), json!(0));
            identities.insert(id.clone(), serde_json::to_value(identity).unwrap());
        }
        fs::write(&paths[0], b"BBBBBBBB").unwrap();
        let bytes = serde_json::to_vec(&json!({"version":1,"settings":crate::settings::Settings::defaults("",4),"files":files,"states":states,"modified":modified,"identities":identities})).unwrap();
        fs::write(root.join("batch-queue.json"), &bytes).unwrap();
        let catalog = DropState::default();
        let first = recover_with_budget(&root, &catalog, false, &HashSet::new(), &cancel, 8, false)
            .unwrap();
        let failures = first["intake"]["errors"].as_array().unwrap();
        assert!(failures
            .iter()
            .any(|e| e["fileId"] == ids[0] && e["deferred"] == false));
        assert!(failures
            .iter()
            .any(|e| e["fileId"] == ids[1] && e["deferred"] == true));
        let excluded = [ids[0].clone()].into_iter().collect();
        let next =
            recover_with_budget(&root, &catalog, false, &excluded, &cancel, 8, false).unwrap();
        assert_eq!(next["intake"]["files"][0]["id"], ids[1]);
        assert_eq!(fs::read(root.join("batch-queue.json")).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
}
