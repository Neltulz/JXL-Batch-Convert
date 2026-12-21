use super::*;
use std::fs;

fn commit(reviews: &Reviews, path: &Path, token: &str) -> Result<Outcome, String> {
    reviews.commit(
        path,
        token,
        &BatchCoordinator::default(),
        &AtomicBool::new(false),
    )
}

#[test]
fn review_includes_hidden_old_and_interrupted_artifacts_without_following_record_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profile");
    let source = dir.path().join("source.png");
    let output = dir.path().join("output.jxl");
    let id = uuid::Uuid::new_v4().to_string();
    let queue = serde_json::to_vec(&serde_json::json!({
        "version":1,"settings":{},"files":[{"id":id,"path":source}],"states":{id.clone():"active"},"modified":{}
    })).unwrap();
    fs::create_dir_all(root.join("recovered-provenance")).unwrap();
    fs::create_dir(root.join("saved-for-later-v1")).unwrap();
    let kept = [
        root.join("saved-for-later-v1/entries"),
        source.clone(),
        output.clone(),
        root.join("recovered-provenance/record"),
        root.join("recovered-provenance-fresh-v1"),
        root.join("recovered-provenance-v1"),
        root.join("tauri-settings-v1.json"),
        root.join("batch-queue.json.archived-user.json"),
        root.join("batch-queue.json.somebody.1.tmp"),
        root.join("other.jpg"),
    ];
    for path in &kept {
        fs::write(path, b"keep").unwrap();
    }
    fs::write(root.join("batch-queue.json"), &queue).unwrap();
    fs::write(root.join("batch-queue.json.13.1.tmp"), b"incomplete").unwrap();
    fs::write(
        root.join(crate::history_visibility::archive_key(&id)),
        b"hidden-v1",
    )
    .unwrap();
    for _ in 0..35 {
        fs::write(
            root.join(format!(
                "batch-queue.json.archived-{}.json",
                uuid::Uuid::new_v4()
            )),
            &queue,
        )
        .unwrap();
    }
    for folder in [
        "batch-journal",
        "batch-scratch",
        "original-actions",
        "move-actions",
        "recycle-actions",
    ] {
        fs::create_dir_all(root.join(folder).join("pending")).unwrap();
        fs::write(root.join(folder).join("pending/unknown.bin"), b"scratch").unwrap();
    }
    fs::write(
        root.join("batch-journal/intent.json"),
        serde_json::to_vec(&serde_json::json!({"source":source,"destination":output})).unwrap(),
    )
    .unwrap();
    let reviews = Reviews::default();
    let preview = reviews.preview(&root, &AtomicBool::new(false)).unwrap();
    assert_eq!(preview.items.len(), 49);
    assert_eq!(preview.retained.len(), 3);
    assert!(preview.retained.contains(&root.join("other.jpg")));
    assert!(preview
        .items
        .iter()
        .any(|item| item.category == "Temporary checkpoint" && item.warning.is_some()));
    assert!(preview
        .items
        .iter()
        .any(|item| item.category == "Batch journal"
            && item.entries.iter().any(|e| Path::new(&e.path) == output)));
    assert_eq!(
        preview
            .items
            .iter()
            .filter(|i| i.category == "Archived queue")
            .count(),
        35
    );
    assert!(preview
        .items
        .iter()
        .all(|i| i.path.exists() && !kept.contains(&i.path)));
    assert!(preview
        .items
        .iter()
        .any(|i| i.entries.iter().any(|row| Path::new(&row.path) == source)));
    let result = commit(&reviews, &root, &preview.token).unwrap();
    assert_eq!(result.deleted, preview.items.len());
    assert!(result.failures.is_empty());
    assert!(commit(&reviews, &root, &preview.token).is_err());
    for path in kept {
        assert_eq!(fs::read(path).unwrap(), b"keep");
    }
    assert!(reviews
        .preview(&root, &AtomicBool::new(false))
        .unwrap()
        .items
        .is_empty());
}

#[test]
fn stale_new_replaced_or_modified_plan_cannot_delete_anything() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let queue = root.join("batch-queue.json");
    let reviews = Reviews::default();
    let preview = || {
        reviews
            .preview(root, &AtomicBool::new(false))
            .unwrap()
            .token
    };
    fs::write(&queue, b"old").unwrap();
    let token = preview();
    fs::write(&queue, b"new").unwrap();
    assert!(commit(&reviews, root, &token).is_err());
    let token = preview();
    fs::rename(&queue, root.join("unrelated")).unwrap();
    fs::write(&queue, b"new").unwrap();
    assert!(commit(&reviews, root, &token).is_err());
    let token = preview();
    fs::create_dir(root.join("batch-scratch")).unwrap();
    assert!(commit(&reviews, root, &token).is_err());
    let token = preview();
    fs::write(root.join("unexpected"), b"retained").unwrap();
    assert!(commit(&reviews, root, &token).is_err());
    let token = preview();
    let _newer = preview();
    assert!(commit(&reviews, root, &token).is_err());
    assert_eq!(fs::read(&queue).unwrap(), b"new");
}

#[test]
fn hard_links_and_redirected_folders_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = root.join("keep");
    fs::write(&source, b"preserve").unwrap();
    let queue = root.join("batch-queue.json");
    fs::hard_link(&source, &queue).unwrap();
    assert!(Reviews::default()
        .preview(root, &AtomicBool::new(false))
        .is_err());
    fs::remove_file(&queue).unwrap();
    let external = tempfile::tempdir().unwrap();
    if std::os::windows::fs::symlink_dir(external.path(), root.join("batch-journal")).is_ok() {
        assert!(Reviews::default()
            .preview(root, &AtomicBool::new(false))
            .is_err());
    }
    assert_eq!(fs::read(&source).unwrap(), b"preserve");
}

#[test]
fn unreviewed_child_added_during_disposal_is_preserved_and_parent_failure_reported() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let folder = root.join("batch-scratch/nested");
    fs::create_dir_all(&folder).unwrap();
    let artifact = folder.join("reviewed");
    fs::write(&artifact, b"old").unwrap();
    let pinned = scan(root, true, &AtomicBool::new(false)).unwrap();
    assert!(fs::rename(&artifact, folder.join("moved")).is_err());
    let new = folder.join("new");
    fs::write(&new, b"preserve").unwrap();
    let result = pinned.dispose();
    assert_eq!(result.deleted, 1);
    assert_eq!(result.failures.len(), 1);
    assert_eq!(result.failures[0].path, folder);
    assert_eq!(fs::read(new).unwrap(), b"preserve");
    assert!(!artifact.exists());
}

#[test]
fn locked_reviewed_file_and_expired_token_fail_before_any_disposition() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let queue = root.join("batch-queue.json");
    let journal = root.join("batch-journal");
    fs::create_dir(&journal).unwrap();
    let record = journal.join("locked.json");
    fs::write(&queue, b"interrupted").unwrap();
    fs::write(&record, b"broken").unwrap();
    let reviews = Reviews::default();
    let preview = || reviews.preview(root, &AtomicBool::new(false)).unwrap();
    let expired = preview();
    reviews.0.lock().unwrap().as_mut().unwrap().created -= Duration::from_secs(901);
    assert!(commit(&reviews, root, &expired.token).is_err());
    let current = preview();
    assert!(current.items.iter().all(|item| item.warning.is_some()));
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&record)
        .unwrap();
    let error = commit(&reviews, root, &current.token).err().unwrap();
    assert!(error.contains("locked.json"));
    drop(held);
    assert_eq!(fs::read(queue).unwrap(), b"interrupted");
    assert_eq!(fs::read(record).unwrap(), b"broken");
    assert!(commit(&reviews, root, &current.token).is_err());
}

#[test]
fn empty_plan_only_revokes_session_review_on_confirmed_commit() {
    let profile = tempfile::tempdir().unwrap();
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let source = root.join("source.png");
    let output = root.join("out.jxl");
    fs::write(&source, b"owned source").unwrap();
    let cancel = AtomicBool::new(false);
    let stage =
        crate::output_transaction::StagedOutput::create(root, &root.join("journal")).unwrap();
    stage
        .write_bounded(b"verified output", 1024, &cancel)
        .unwrap();
    let verified = stage.capture_after_encoding(&cancel).unwrap();
    let snapshot = crate::source_identity::SourceSnapshot::capture(&source, &cancel).unwrap();
    let receipt = crate::output_commit::commit_png(
        crate::pixel_conversion::ConvertedStage::fixture(stage, verified, source.clone(), snapshot),
        &source,
        &output,
        &cancel,
    )
    .unwrap();
    let coordinator = BatchCoordinator::default();
    let registry = coordinator.review_receipts();
    let id = uuid::Uuid::new_v4().to_string();
    registry.insert(id.clone(), receipt, true).unwrap();
    let reviews = Reviews::default();
    let preview = reviews.preview(profile.path(), &cancel).unwrap();
    assert!(preview.items.is_empty());
    let pending = registry.get(&id).unwrap();
    let outcome = reviews
        .commit(profile.path(), &preview.token, &coordinator, &cancel)
        .unwrap();
    assert_eq!(outcome.deleted, 0);
    assert!(outcome.failures.is_empty());
    assert!(registry.get(&id).is_err());
    assert!(registry.consume(&id, &pending).is_err());
    assert_eq!(fs::read(source).unwrap(), b"owned source");
    assert_eq!(fs::read(output).unwrap(), b"verified output");
}
