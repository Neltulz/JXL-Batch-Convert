use super::*;
use crate::source_identity::SourceSnapshot;
use serde_json::json;
use std::fs;

struct Batch {
    dir: tempfile::TempDir,
    ids: Vec<String>,
    sources: HashMap<String, PathBuf>,
    catalog: DropState,
}

impl Batch {
    fn new(names: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("nested");
        fs::create_dir(&nested).unwrap();
        for name in names {
            fs::write(nested.join(name), b"original").unwrap();
        }
        let catalog = DropState::default();
        let loaded = drop_intake::build_result(
            crate::catalog::discover(&[dir.path().to_owned()], &[]),
            &catalog,
        )
        .unwrap();
        let mut ids = Vec::new();
        let mut sources = HashMap::new();
        let mut data = json!({"version":1,"settings":{},"files":[],"states":{},"results":{},"modified":{},"identities":{}});
        for row in loaded.files {
            let id = row.id();
            let path = catalog.resolve_id(id).unwrap();
            let identity = SourceSnapshot::capture(&path, &AtomicBool::new(false))
                .unwrap()
                .identity;
            data["states"][id] = json!("succeeded");
            data["results"][id] = json!({"name":"input","status":"success"});
            data["identities"][id] = json!(identity);
            let mut file = json!({"id":id,"path":path});
            if path.ends_with("reviewed.iff") {
                file["reviewedChoices"] = json!({"version":1,"reviewedIdentity":identity,"color":"srgb","iffAlpha":"straight","encoding":{"effort":5}});
            }
            data["files"].as_array_mut().unwrap().push(file);
            ids.push(id.to_owned());
            sources.insert(id.to_owned(), path);
        }
        fs::write(
            dir.path().join("batch-queue.json"),
            serde_json::to_vec(&data).unwrap(),
        )
        .unwrap();
        Self {
            dir,
            ids,
            sources,
            catalog,
        }
    }
    fn save(&self) -> Saved {
        save(
            self.dir.path(),
            &self.catalog,
            self.ids.clone(),
            self.sources.clone(),
        )
        .unwrap()
    }
}

#[test]
fn restart_restores_choices_and_layout_and_repeated_saves_are_idempotent() {
    let batch = Batch::new(&["reviewed.iff"]);
    let saved = batch.save();
    let id = saved.entries[0].id.clone();
    assert_eq!(batch.save().entries[0].id, id);
    let root = batch.dir.path();
    assert_eq!(list(root).unwrap().len(), 1);
    let restarted = DropState::default();
    let restored = restore(root, &restarted, vec![id], vec![]).unwrap();
    assert!(restored.entries.is_empty());
    let file = &restored.intake.files[0];
    assert_eq!(
        restarted.resolve_id(file.file.id()).unwrap(),
        batch.sources[&batch.ids[0]]
    );
    let row = serde_json::to_value(file).unwrap();
    assert_eq!(row["relativeDirectory"], "nested");
    assert_eq!(row["encodingOverrides"], json!({"effort":5}));
    assert_eq!(row["iffAlpha"], "straight");
    assert_eq!(row["colorInterpretation"], "srgb");
    assert!(row["reviewedSourceIdentity"].is_object());
    assert!(list(root).unwrap().is_empty());
}

#[test]
fn changed_missing_and_active_files_stay_saved_while_others_restore() {
    let batch = Batch::new(&["a.png", "b.png", "c.png", "d.png"]);
    let root = batch.dir.path();
    fs::remove_file(&batch.sources[&batch.ids[0]]).unwrap();
    let saved = batch.save();
    fs::write(&batch.sources[&batch.ids[1]], b"changed").unwrap();
    let ids = saved.entries.iter().map(|entry| entry.id.clone()).collect();
    let restored = restore(root, &batch.catalog, ids, vec![batch.ids[2].clone()]).unwrap();
    assert_eq!(restored.intake.files.len(), 1);
    assert_eq!(restored.intake.errors.len(), 3);
    assert_eq!(list(root).unwrap().len(), 3);
    let ids = restored.entries.into_iter().map(|entry| entry.id).collect();
    assert!(forget(root, ids).unwrap().is_empty());
    assert_eq!(fs::read(&batch.sources[&batch.ids[1]]).unwrap(), b"changed");
    assert_eq!(
        fs::read(&batch.sources[&batch.ids[2]]).unwrap(),
        b"original"
    );
}

#[test]
fn verified_late_move_follows_original_and_preserves_review() {
    let batch = Batch::new(&["reviewed.iff"]);
    let root = batch.dir.path();
    let saved = batch.save();
    let path = &batch.sources[&batch.ids[0]];
    let destination = path.parent().unwrap().join("moved.iff");
    fs::rename(path, &destination).unwrap();
    let identity = SourceSnapshot::capture(&destination, &AtomicBool::new(false))
        .unwrap()
        .identity;
    moved(root, path, &destination, &identity).unwrap();
    let restored = restore(
        root,
        &DropState::default(),
        vec![saved.entries[0].id.clone()],
        vec![],
    )
    .unwrap();
    let row = serde_json::to_value(&restored.intake.files[0]).unwrap();
    assert_eq!(row["name"], "moved.iff");
    assert_eq!(row["reviewedSourceIdentity"], json!(identity));
    assert_eq!(row["iffAlpha"], "straight");
    assert_eq!(fs::read(destination).unwrap(), b"original");
}

#[test]
fn rejects_untrusted_ids_stale_checkpoint_and_tampered_manifest() {
    let batch = Batch::new(&["a.png"]);
    let root = batch.dir.path();
    assert!(check_ids(&["C:/other.jpg".to_owned()], false).is_err());
    assert!(check_ids(&[batch.ids[0].clone(), batch.ids[0].clone()], false).is_err());
    assert!(save(root, &batch.catalog, batch.ids.clone(), HashMap::new()).is_err());
    let saved = batch.save();
    let mut modified = checkpoint(root).unwrap();
    modified
        .states
        .insert(batch.ids[0].clone(), QueueState::Failed);
    fs::write(
        root.join("batch-queue.json"),
        serde_json::to_vec(&modified).unwrap(),
    )
    .unwrap();
    assert!(save(
        root,
        &batch.catalog,
        batch.ids.clone(),
        batch.sources.clone()
    )
    .is_err());
    assert_eq!(list(root).unwrap()[0].id, saved.entries[0].id);
    fs::write(root.join(storage::DIRECTORY).join("entries"), b"[]").unwrap();
    assert!(list(root).is_err());
    assert!(forget(root, vec![saved.entries[0].id.clone()]).is_err());
    assert_eq!(
        fs::read(root.join(storage::DIRECTORY).join("entries")).unwrap(),
        b"[]"
    );
}

#[test]
fn restore_pins_original_and_parent_and_failed_commit_does_not_register() {
    use std::os::windows::fs::OpenOptionsExt;
    let batch = Batch::new(&["a.png"]);
    let root = batch.dir.path();
    let saved = batch.save();
    let id = saved.entries[0].id.clone();
    let original = &batch.sources[&batch.ids[0]];
    let parent = original.parent().unwrap();
    let mut blocker = None;
    // An existing active catalog entry with a different layout must remain
    // untouched when the saved list cannot be updated.
    let catalog = DropState::default();
    let first =
        drop_intake::build_result(crate::catalog::discover(&[original.clone()], &[]), &catalog)
            .unwrap();
    let first_id = first.files[0].id();
    assert!(catalog
        .resolve_queue_entry(first_id)
        .unwrap()
        .1
        .as_os_str()
        .is_empty());
    let result = restore_with_hook(root, &catalog, vec![id.clone()], vec![], || {
        assert!(fs::rename(original, parent.join("other.png")).is_err());
        assert!(fs::rename(parent, root.join("replacement")).is_err());
        assert!(fs::write(original, b"replacement").is_err());
        blocker = Some(
            fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(root.join(storage::DIRECTORY).join("entries"))
                .unwrap(),
        );
    });
    assert!(result.is_err());
    drop(blocker);
    assert!(catalog
        .resolve_queue_entry(first_id)
        .unwrap()
        .1
        .as_os_str()
        .is_empty());
    assert_eq!(list(root).unwrap()[0].id, id);
    assert_eq!(fs::read(original).unwrap(), b"original");
    let retry = restore(root, &catalog, vec![id], vec![]).unwrap();
    assert_eq!(retry.intake.files.len(), 1);
    assert_eq!(
        catalog.resolve_queue_entry(first_id).unwrap().1,
        Path::new("nested")
    );
}

#[test]
fn manual_save_needs_no_checkpoint_and_round_trips_reviewed_options() {
    let batch = Batch::new(&["manual.exr", "untouched.png"]);
    let root = batch.dir.path();
    fs::remove_file(root.join("batch-queue.json")).unwrap();
    let (id, path) = batch
        .sources
        .iter()
        .find(|(_, path)| path.ends_with("manual.exr"))
        .unwrap();
    let identity = SourceSnapshot::capture(path, &AtomicBool::new(false))
        .unwrap()
        .identity;
    let request = json!({"fileIds":[id],"colorInterpretations":{id:"linear-srgb"},
        "encodingOverrides":{id:{"effort":5}},"exrSelections":{id:{"layer":"beauty"}},
        "reviewedSourceIdentities":{id:identity}});
    let saved = manual::save_with_hook(
        root,
        &batch.catalog,
        serde_json::from_value(request.clone()).unwrap(),
        || {
            assert!(fs::write(path, b"replacement").is_err());
            assert!(fs::rename(path, path.with_file_name("replacement.exr")).is_err());
            assert!(fs::rename(path.parent().unwrap(), root.join("renamed")).is_err());
        },
    )
    .unwrap();
    assert_eq!(saved.saved_ids, vec![id.clone()]);
    assert!(saved.errors.is_empty());
    let repeated = manual::save_selected(
        root,
        &batch.catalog,
        serde_json::from_value(request).unwrap(),
    )
    .unwrap();
    assert_eq!(repeated.entries.len(), 1);
    assert_eq!(saved.entries[0].id, repeated.entries[0].id);
    let restored = restore(
        root,
        &DropState::default(),
        vec![saved.entries[0].id.clone()],
        vec![],
    )
    .unwrap();
    let file = serde_json::to_value(&restored.intake.files[0]).unwrap();
    assert_eq!(file["relativeDirectory"], "nested");
    assert_eq!(file["colorInterpretation"], "linear-srgb");
    assert_eq!(file["reviewedSourceIdentity"], json!(identity));
    assert_eq!(file["encodingOverrides"], json!({"effort":5}));
    assert_eq!(file["exrSelection"], json!({"layer":"beauty"}));
    assert_eq!(fs::read(path).unwrap(), b"original");
    assert_eq!(
        fs::read(root.join("nested/untouched.png")).unwrap(),
        b"original"
    );
    assert!(!root.join("batch-queue.json").exists());
}

#[test]
fn manual_save_rejects_foreign_ids_paths_and_invalid_or_unbound_choices() {
    let batch = Batch::new(&["photo.iff"]);
    let root = batch.dir.path();
    let id = &batch.ids[0];
    let foreign = uuid::Uuid::new_v4().to_string();
    let identity = SourceSnapshot::capture(&batch.sources[id], &AtomicBool::new(false))
        .unwrap()
        .identity;
    assert!(serde_json::from_value::<manual::Request>(
        json!({"fileIds":[id],"path":"C:/other.jpg"})
    )
    .is_err());
    for request in [
        json!({"fileIds":[id,foreign]}),
        json!({"fileIds":[id,id]}),
        json!({"fileIds":[id],"reviewedSourceIdentities":{&foreign:identity}}),
        json!({"fileIds":[id],"iffAlphaAssociations":{id:"straight"}}),
        json!({"fileIds":[id],"reviewedSourceIdentities":{id:identity},"exrSelections":{id:{"layer":"rgb"}}}),
        json!({"fileIds":[id],"reviewedSourceIdentities":{id:identity},"encodingOverrides":{id:{"effort":99}}}),
    ] {
        assert!(manual::save_selected(
            root,
            &batch.catalog,
            serde_json::from_value(request).unwrap()
        )
        .is_err());
    }
    assert!(list(root).unwrap().is_empty());
}

#[test]
fn manual_save_only_confirms_available_and_unchanged_rows() {
    let batch = Batch::new(&["reviewed.iff", "gone.png", "keep.png"]);
    let root = batch.dir.path();
    let (reviewed, path) = batch
        .sources
        .iter()
        .find(|(_, path)| path.ends_with("reviewed.iff"))
        .unwrap();
    let identity = SourceSnapshot::capture(path, &AtomicBool::new(false))
        .unwrap()
        .identity;
    fs::write(path, b"changed after review").unwrap();
    fs::remove_file(root.join("nested/gone.png")).unwrap();
    let request = json!({"fileIds":batch.ids,"reviewedSourceIdentities":{reviewed:identity},"iffAlphaAssociations":{reviewed:"straight"}});
    let saved = manual::save_selected(
        root,
        &batch.catalog,
        serde_json::from_value(request).unwrap(),
    )
    .unwrap();
    assert_eq!(saved.errors.len(), 2);
    assert!(saved.errors.iter().any(|e| e.file_id == *reviewed));
    assert_eq!(saved.entries.len(), 1);
    assert_eq!(saved.entries[0].name, "keep.png");
    assert_eq!(saved.saved_ids.len(), 1);
    assert!(batch.sources[&saved.saved_ids[0]].ends_with("keep.png"));
    assert_eq!(fs::read(path).unwrap(), b"changed after review");
}
