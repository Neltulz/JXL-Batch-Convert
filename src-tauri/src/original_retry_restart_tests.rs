use super::*;
use crate::{original_protection_evidence::AutomaticReceipt, original_retry_store as store};
use std::{path::Path, time::Duration};

fn bin() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin")
}
fn decoder() -> PathBuf {
    bin().join("djxl.exe")
}
fn inventory(root: &Path) -> Vec<crate::original_action_retry::RetryReview> {
    store::list(
        &root.join("journal"),
        &decoder(),
        &ReceiptRegistry::default(),
    )
    .unwrap()
}
fn restart(root: &Path) -> (Arc<DropState>, MoveRuntime) {
    let catalog = Arc::new(DropState::default());
    let runtime = MoveRuntime::from_parts(
        Arc::new(BatchCoordinator::default()),
        catalog.clone(),
        ThumbnailState::default(),
        root.join("journal"),
    );
    (catalog, runtime)
}
fn record(id: &str, entry: RetryEntry) -> String {
    let key = store::id(entry.receipt.commit()).unwrap().to_owned();
    let registry = ReceiptRegistry::default();
    registry
        .insert_retry(
            id.into(),
            entry.receipt,
            entry.intent,
            entry.keep_if_not_smaller,
        )
        .unwrap();
    assert!(registry.get_retry(id).unwrap().durable);
    registry.clear().unwrap();
    key
}
fn execute(
    root: &Path,
    key: &str,
    cancel: &AtomicBool,
) -> Result<crate::original_action_retry::RetryReview, String> {
    let catalog = Arc::new(DropState::default());
    let coordinator = Arc::new(BatchCoordinator::default());
    let journal = root.join("journal");
    let runtime = MoveRuntime::from_parts(
        coordinator.clone(),
        catalog.clone(),
        ThumbnailState::default(),
        journal.clone(),
    );
    let result = crate::original_retry_service::RetryService {
        coordinator: &coordinator,
        catalog: &catalog,
        runtime: &runtime,
        journal: &journal,
        decoder: &decoder(),
    }
    .run(
        key,
        |_| !cancel.load(std::sync::atomic::Ordering::Relaxed),
        |_| {},
    );
    assert!(catalog.recovered_history().unwrap().is_empty());
    result
}
fn move_entry() -> (PathBuf, String, RetryEntry) {
    let (root, _, id, _, entry) = fixture(
        |p| RetryIntent::Move {
            destination: p.join("Originals").join("renamed.png"),
            prepare_subfolder: true,
        },
        false,
    );
    (root, id, entry)
}

fn drift_change_time(source: &Path, original: &crate::source_identity::SourceIdentity) {
    use std::os::windows::fs::FileTimesExt;
    std::thread::sleep(Duration::from_millis(50));
    fs::OpenOptions::new()
        .write(true)
        .open(source)
        .unwrap()
        .set_times(fs::FileTimes::new().set_created(
            std::time::UNIX_EPOCH + Duration::from_secs(1_500_000_000),
        ))
        .unwrap();
    let mut live = SourceSnapshot::capture(source, &AtomicBool::new(false))
        .unwrap()
        .identity;
    assert_ne!(live.changed, original.changed);
    live.changed.clone_from(&original.changed);
    assert_eq!(&live, original);
}

#[test]
fn saved_move_restores_live_identity_after_sync_and_keeps_original_evidence() {
    let (root, id, entry) = move_entry();
    let original = entry.receipt.commit().source_identity().clone();
    let key = record(&id, entry);
    let source = root.join("source.png");
    drift_change_time(&source, &original);
    assert_eq!(inventory(&root)[0].retry_action, Some("move"));
    let target = root.join("Originals/renamed.png");
    fs::create_dir(target.parent().unwrap()).unwrap();
    fs::write(&target, b"occupied").unwrap();
    let cancel = AtomicBool::new(false);
    assert!(execute(&root, &key, &cancel).unwrap_err().contains("Destination exists"));
    assert_eq!(fs::read(&target).unwrap(), b"occupied");
    assert_eq!(fs::read(&source).unwrap(), b"original source pixels");
    let saved = store::load(&root.join("journal"), &key, &decoder()).unwrap();
    assert_eq!(saved.entry.receipt.commit().source_identity(), &original);
    fs::remove_file(&target).unwrap();
    assert_eq!(execute(&root, &key, &cancel).unwrap().status, "moved");
    assert!(!source.exists());
    assert_eq!(fs::read(&target).unwrap(), b"original source pixels");
    assert_eq!(fs::read(root.join("output.jxl")).unwrap(), b"verified published output");
    assert!(inventory(&root).is_empty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn sync_change_time_still_blocks_saved_delete_and_recycle_before_preservation() {
    for intent in [RetryIntent::Delete, RetryIntent::Recycle { decoder: decoder() }] {
        let (root, _, id, _, entry) = fixture(|_| intent, true);
        let original = entry.receipt.commit().source_identity().clone();
        let key = record(&id, entry);
        let source = root.join("source.png");
        drift_change_time(&source, &original);
        assert_eq!(inventory(&root)[0].retry_action, None);
        let saved = store::load(&root.join("journal"), &key, &decoder()).unwrap();
        assert!(saved.entry.check_files(&AtomicBool::new(false)).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"original source pixels");
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn collision_cancel_and_success_across_batches_and_restart() {
    let (root, id, entry) = move_entry();
    let target = root.join("Originals").join("renamed.png");
    fs::create_dir(target.parent().unwrap()).unwrap();
    fs::write(&target, b"occupied").unwrap();
    let key = record(&id, entry);
    let row = inventory(&root).pop().unwrap();
    assert_eq!(row.id, key);
    assert_eq!(row.retry_storage, Some("restored"));
    assert_eq!(row.retry_action, Some("move"));
    assert_eq!(row.destination_path.as_ref(), Some(&target));
    assert!(execute(&root, &key, &AtomicBool::new(true))
        .unwrap_err()
        .contains("cancelled"));
    assert!(execute(&root, &key, &AtomicBool::new(false))
        .unwrap_err()
        .contains("Destination exists"));
    assert_eq!(fs::read(&target).unwrap(), b"occupied");
    assert_eq!(inventory(&root).len(), 1);
    fs::remove_file(&target).unwrap();
    let journal = root.join("journal");
    let pending = journal
        .join("original-retries")
        .join(format!("{key}.retry"));
    let replay = fs::read(&pending).unwrap();
    assert_eq!(
        execute(&root, &key, &AtomicBool::new(false))
            .unwrap()
            .status,
        "moved"
    );
    assert_eq!(fs::read(&target).unwrap(), b"original source pixels");
    assert_eq!(
        fs::read(root.join("output.jxl")).unwrap(),
        b"verified published output"
    );
    fs::write(pending, replay).unwrap();
    assert!(inventory(&root).is_empty());
    assert!(store::load(&journal, &key, &decoder()).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn inventory_isolates_corrupt_neighbors_and_keeps_claims_inert() {
    let (root, id, entry) = move_entry();
    let journal = root.join("journal");
    let folder = journal.join("original-retries");
    store::plan(&id, entry.receipt.commit(), None, &entry.intent, false).unwrap();
    let key = record(&id, entry);
    let bad = uuid::Uuid::new_v4().to_string();
    let corrupt = folder.join(format!("{bad}.retry"));
    fs::write(&corrupt, b"untrusted").unwrap();
    let rows = inventory(&root);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|r| r.id == bad && r.retry_action.is_none()));
    assert!(rows.iter().any(|r| r.id == key && r.retry_action == Some("move")));

    let pending = folder.join(format!("{key}.retry"));
    let replay = fs::read(&pending).unwrap();
    let saved = store::load(&journal, &key, &decoder()).unwrap();
    drop(saved.claim(&journal).unwrap());
    fs::write(&pending, &replay).unwrap();
    let rows = inventory(&root);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.retry_action.is_none()));
    assert!(rows.iter().any(|r| r.id == key && r.retry_storage == Some("interrupted")));
    assert_eq!(fs::read(corrupt).unwrap(), b"untrusted");
    assert_eq!(fs::read(pending).unwrap(), replay);
    drop(saved);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn interrupted_plan_and_claim_are_visible_but_never_retried() {
    let (root, id, entry) = move_entry();
    let journal = root.join("journal");
    store::plan(&id, entry.receipt.commit(), None, &entry.intent, false).unwrap();
    let row = inventory(&root).pop().unwrap();
    assert_eq!(row.retry_action, None);
    assert_eq!(row.source_path, root.join("source.png"));
    assert_eq!(
        row.destination_path,
        Some(root.join("Originals").join("renamed.png"))
    );
    assert!(store::load(&journal, &row.id, &decoder()).is_err());
    let key = record(&id, entry);
    let saved = store::load(&journal, &key, &decoder()).unwrap();
    drop(saved.claim(&journal).unwrap());
    assert!(saved.claim(&journal).is_err());
    let rows = inventory(&root);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].retry_action, None);
    assert!(rows[0].message.contains("interrupted"));
    assert_eq!(rows[0].source_path, row.source_path);
    assert_eq!(rows[0].destination_path, row.destination_path);
    assert!(execute(&root, &key, &AtomicBool::new(false)).is_err());
    assert!(root.join("source.png").exists());
    let hidden = store::interruption_key(&journal, &key).unwrap();
    crate::history_visibility::hide(&root, &[hidden]).unwrap();
    assert!(inventory(&root).is_empty());
    assert!(store::load(&journal, &key, &decoder()).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn restart_keeps_claimed_review_until_authenticated_matching_outcome_proves_completion() {
    for issue in [
        "missing", "tampered", "incomplete", "wrong-file", "wrong-source",
        "wrong-output", "wrong-action", "wrong-destination", "valid",
    ] {
        let (root, file_id, entry) = move_entry();
        let key = record(&file_id, entry);
        let journal = root.join("journal");
        let saved = store::load(&journal, &key, &decoder()).unwrap();
        // Crash after claiming, including the window after saving an outcome
        // but before the claimed -> complete transition.
        drop(saved.claim(&journal).unwrap());
        let mut completed = saved.entry.review(&file_id);
        assert_eq!(completed.publication_id.as_deref(), Some(key.as_str()));
        completed.status = "moved";
        completed.retry_action = None;
        match issue {
            "incomplete" => completed.status = "blocked",
            "wrong-source" => completed.source_path = root.join("other.png"),
            "wrong-output" => completed.output_path = root.join("other.jxl"),
            "wrong-action" => completed.status = "deleted",
            "wrong-destination" => completed.destination_path = Some(root.join("elsewhere.png")),
            _ => {}
        }
        if issue != "missing" {
            let outcome_file_id = if issue == "wrong-file" {
                uuid::Uuid::new_v4().to_string()
            } else {
                file_id.clone()
            };
            store::save_outcome(&journal, &outcome_file_id, saved.entry.receipt.commit(), &completed)
                .unwrap();
            if issue == "tampered" {
                fs::write(journal.join("original-retries").join(format!("{key}.outcome")), b"untrusted")
                    .unwrap();
            }
        }
        drop(saved);
        let rows = inventory(&root);
        if issue == "valid" {
            assert!(rows.is_empty());
        } else {
            assert_eq!(rows.len(), 1, "{issue}");
            assert_eq!(rows[0].id, key, "{issue}");
            assert_eq!(rows[0].retry_storage, Some("interrupted"), "{issue}");
            assert_eq!(rows[0].retry_action, None, "{issue}");
            assert!(rows[0].message.contains("interrupted"), "{issue}");
        }
        assert!(store::load(&journal, &key, &decoder()).is_err(), "{issue}");
        assert!(root.join("source.png").is_file());
        assert!(!root.join("Originals").exists());
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn admission_gate_remains_but_old_history_does_not_block_move_retry() {
    let (root, id, entry) = move_entry();
    let identity = entry.receipt.commit().source_identity().clone();
    let key = record(&id, entry);
    let cancel = AtomicBool::new(false);
    let lease = crate::admission_lease::acquire(&root).unwrap();
    assert!(execute(&root, &key, &cancel)
        .unwrap_err()
        .contains("active"));
    drop(lease);
    let bad = root
        .join("journal")
        .join(format!("{}.intent.json", uuid::Uuid::new_v4()));
    fs::write(&bad, b"unknown publication").unwrap();
    crate::recovered_registry::append(&root, &identity).unwrap();
    assert_eq!(execute(&root, &key, &cancel).unwrap().status, "moved");
    assert!(bad.exists());
    assert!(!root.join("source.png").exists());
    assert!(root.join("Originals/renamed.png").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn refuses_changed_missing_or_staged_files_and_corrupt_evidence() {
    for issue in [
        "source",
        "same-size-and-mtime",
        "modified",
        "output",
        "missing",
        "staged",
        "record",
        "marker",
        "replacement",
    ] {
        let (root, id, mut entry) = move_entry();
        entry.keep_if_not_smaller = false;
        let marker = entry.receipt.commit().completion_path.clone();
        let key = record(&id, entry);
        let source = root.join("source.png");
        let output = root.join("output.jxl");
        match issue {
            "source" => fs::write(&source, b"original source PIXELS").unwrap(),
            "same-size-and-mtime" => {
                let modified = fs::metadata(&source).unwrap().modified().unwrap();
                fs::write(&source, b"original source PIXELS").unwrap();
                fs::OpenOptions::new().write(true).open(&source).unwrap()
                    .set_modified(modified).unwrap();
            }
            "modified" => {
                fs::OpenOptions::new().write(true).open(&source).unwrap()
                    .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_500_000_000))
                    .unwrap();
            }
            "output" => fs::write(&output, b"verified published OUTPUT").unwrap(),
            "missing" => fs::remove_file(&output).unwrap(),
            "staged" => fs::rename(&source, root.join("staged.png")).unwrap(),
            "record" => {
                let path = root
                    .join("journal/original-retries")
                    .join(format!("{key}.retry"));
                let mut bytes = fs::read(&path).unwrap();
                let index = bytes.len() / 2;
                bytes[index] ^= 1;
                fs::write(path, bytes).unwrap();
            }
            "marker" => fs::remove_file(marker).unwrap(),
            "replacement" => {
                fs::rename(&source, root.join("old.png")).unwrap();
                fs::copy(root.join("old.png"), &source).unwrap();
            }
            _ => {}
        }
        let row = inventory(&root).pop().unwrap();
        assert_eq!(row.retry_action, None, "{issue}");
        assert!(
            execute(&root, &key, &AtomicBool::new(false)).is_err(),
            "{issue}"
        );
        assert!(!root.join("Originals").exists());
        assert!(source.exists() || root.join("staged.png").exists());
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn saved_move_retry_ignores_older_size_retention_setting() {
    let (root, id, mut entry) = move_entry();
    entry.keep_if_not_smaller = true;
    let key = record(&id, entry);
    let row = inventory(&root).pop().unwrap();
    assert_eq!(row.retry_action, Some("move"));
    execute(&root, &key, &AtomicBool::new(false)).unwrap();
    assert!(!root.join("source.png").exists());
    assert!(root.join("Originals/renamed.png").is_file());
    assert!(root.join("output.jxl").is_file());
    fs::remove_dir_all(root).unwrap();
}

fn real_png(recycle: bool) -> (PathBuf, String, RetryEntry) {
    let root = std::env::temp_dir().join(format!("jxl-retry-png-{}", uuid::Uuid::new_v4()));
    assert!(crate::recovered_registry::prepare_new_profile(&root).unwrap());
    let source = root.join("source.png");
    let mut png = png::Encoder::new(fs::File::create(&source).unwrap(), 2, 1);
    png.set_color(png::ColorType::Rgb);
    png.set_depth(png::BitDepth::Eight);
    png.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    png.write_header()
        .unwrap()
        .write_image_data(&[1, 2, 3, 4, 5, 6])
        .unwrap();
    let cancel = AtomicBool::new(false);
    let tools = bin();
    let inspector = tools.join("jxlinfo.exe");
    let stage = crate::pixel_conversion::convert_png(
        &source,
        &root,
        &root.join("journal"),
        crate::pixel_conversion::Tools {
            encoder: &tools.join("cjxl.exe"),
            decoder: &decoder(),
            inspector: &inspector,
        },
        &cancel,
        Duration::from_secs(30),
    )
    .unwrap();
    let commit =
        crate::output_commit::commit_png(stage, &source, &root.join("output.jxl"), &cancel)
            .unwrap();
    let verified = AutomaticReceipt::png(commit, &decoder(), &inspector, false, &cancel).unwrap();
    let intent = if recycle {
        RetryIntent::Recycle {
            decoder: root.join("old-install/djxl.exe"),
        }
    } else {
        RetryIntent::Delete
    };
    let entry = RetryEntry {
        receipt: RetryReceipt::Verified(verified),
        intent,
        keep_if_not_smaller: false,
        durable: false,
    };
    (root, uuid::Uuid::new_v4().to_string(), entry)
}

#[test]
fn real_png_delete_after_reader_failure_rechecks_preservation_without_encoding() {
    let (root, id, entry) = real_png(false);
    let (catalog, runtime) = restart(&root);
    let cancel = AtomicBool::new(false);
    entry.restore_catalog(&id, &catalog, &cancel).unwrap();
    let reader = catalog.begin_catalog_read(&id).unwrap();
    let (send, _) = mpsc::channel();
    assert!(tauri::async_runtime::block_on(entry.execute(&id, &runtime, &cancel, &send)).is_err());
    drop(reader);
    let hash = entry.receipt.commit().output_identity().clone();
    let key = record(&id, entry);
    assert_eq!(inventory(&root)[0].retry_action, Some("delete"));
    assert!(root.join("source.png").exists());
    assert_eq!(execute(&root, &key, &cancel).unwrap().status, "deleted");
    assert!(!root.join("source.png").exists());
    assert_eq!(
        SourceSnapshot::capture(&root.join("output.jxl"), &cancel)
            .unwrap()
            .identity,
        hash
    );
    assert!(inventory(&root).is_empty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn recycle_reload_uses_current_bundled_tools_and_refuses_staging_or_unverified_receipts() {
    let (root, id, entry) = real_png(true);
    let (catalog, runtime) = restart(&root);
    let cancel = AtomicBool::new(false);
    entry.restore_catalog(&id, &catalog, &cancel).unwrap();
    let (send, _) = mpsc::channel();
    assert!(tauri::async_runtime::block_on(entry.execute(&id, &runtime, &cancel, &send)).is_err());
    let key = record(&id, entry);
    let saved = store::load(&root.join("journal"), &key, &decoder()).unwrap();
    assert!(saved.entry.validate_intent().is_err());
    let verified = saved.authorize(&decoder(), &cancel).unwrap();
    assert!(
        matches!(verified.entry.intent,RetryIntent::Recycle{decoder:ref path} if path==&decoder())
    );
    fs::rename(root.join("source.png"), root.join("staged.png")).unwrap();
    assert_eq!(inventory(&root)[0].retry_action, None);
    assert!(execute(&root, &key, &cancel).is_err());
    assert!(root.join("staged.png").exists());
    fs::remove_dir_all(root).unwrap();
    let (root, _, id, _, entry) = fixture(|_| RetryIntent::Delete, true);
    let key = record(&id, entry);
    assert!(execute(&root, &key, &cancel).is_err());
    assert!(root.join("source.png").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "Explicit integration check recycles only a generated temporary PNG using the bundled no-UI helper"]
fn real_png_recycle_after_restart() {
    let (root, id, entry) = real_png(true);
    let key = record(&id, entry);
    let result = execute(&root, &key, &AtomicBool::new(false)).unwrap();
    assert_eq!(result.status, "recycled");
    assert!(!root.join("source.png").exists());
    assert!(!result.staging_path.unwrap().exists());
    assert!(result.output_path.is_file());
    assert!(inventory(&root).is_empty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn session_only_removals_recheck_preservation_when_storage_fails() {
    for recycle in [false, true] {
        let (root, _, id, _, entry) = fixture(
            |_| {
                if recycle {
                    RetryIntent::Recycle { decoder: decoder() }
                } else {
                    RetryIntent::Delete
                }
            },
            true,
        );
        // This fixture has matching identities but no real JPEG reconstruction.
        // Make storage unavailable so only the live receipt remains.
        let journal = root.join("journal");
        fs::write(journal.join("original-retries"), b"occupied").unwrap();
        let catalog = Arc::new(DropState::default());
        let coordinator = Arc::new(BatchCoordinator::default());
        let registry = coordinator.review_receipts();
        registry
            .insert_retry(id.clone(), entry.receipt, entry.intent, false)
            .unwrap();
        assert!(!registry.get_retry(&id).unwrap().durable);
        let rows = store::list(&journal, &decoder(), &registry).unwrap();
        assert!(rows
            .iter()
            .any(|r| r.id == id && r.retry_storage == Some("session")));
        let runtime = MoveRuntime::from_parts(
            coordinator.clone(),
            catalog.clone(),
            ThumbnailState::default(),
            journal.clone(),
        );
        let error = crate::original_retry_service::RetryService {
            coordinator: &coordinator,
            catalog: &catalog,
            runtime: &runtime,
            journal: &journal,
            decoder: &decoder(),
        }
        .run(&id, |_| true, |_| panic!("No mutation should be attempted"))
        .unwrap_err();
        assert!(
            error.contains("Preservation verification failed"),
            "{error}"
        );
        assert!(root.join("source.png").is_file());
        assert!(root.join("output.jxl").is_file());
        assert!(registry.get_retry(&id).is_ok());
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn reconstructed_jpeg_with_metadata_is_verified_again_after_restart() {
    let root = std::env::temp_dir().join(format!("jxl-retry-jpeg-{}", uuid::Uuid::new_v4()));
    assert!(crate::recovered_registry::prepare_new_profile(&root).unwrap());
    let source = root.join("source.jpg");
    let cancel = AtomicBool::new(false);
    let timeout = Duration::from_secs(30);
    crate::process_runner::run_tool(
        &bin().join("imagemagick/magick.exe"),
        &[
            "-size".into(),
            "4x4".into(),
            "xc:red".into(),
            "-set".into(),
            "comment".into(),
            "preserve this metadata".into(),
            source.as_os_str().into(),
        ],
        &cancel,
        timeout,
    )
    .unwrap();
    let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
    let stage = crate::pixel_conversion::convert_jpeg_lossless(
        &source,
        &root,
        &root.join("journal"),
        &bin().join("cjxl.exe"),
        &decoder(),
        &cancel,
        timeout,
        &identity,
    )
    .unwrap();
    let output = root.join("output.jxl");
    let commit = crate::output_commit::commit_png(stage, &source, &output, &cancel).unwrap();
    let entry = RetryEntry {
        receipt: RetryReceipt::Verified(crate::jpeg_batch::JpegReceipt::fixture(commit).into()),
        intent: RetryIntent::Delete,
        keep_if_not_smaller: false,
        durable: false,
    };
    let key = record(&uuid::Uuid::new_v4().to_string(), entry);
    assert_eq!(execute(&root, &key, &cancel).unwrap().status, "deleted");
    assert!(!source.exists());
    assert!(
        crate::jpeg_reconstruction::verify(&output, &decoder(), &identity, &cancel, timeout)
            .unwrap()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn bootstrap_reconciles_only_the_completed_publication_in_current_and_archived_results() {
    use serde_json::json;
    let (root, id, entry) = move_entry();
    let identity = entry.receipt.commit().source_identity().clone();
    let source = entry.receipt.commit().source_path().to_owned();
    let output = entry.receipt.commit().destination.clone();
    let key = record(&id, entry);
    let completed = execute(&root, &key, &AtomicBool::new(false)).unwrap();
    // Model a subsequent process with a clean settings service. Only the
    // protected completion record and the saved queues are needed for display.
    let profile = root.join("profile");
    let directory = profile.join("batch-journal/original-retries");
    fs::create_dir_all(&directory).unwrap();
    let filename = format!("{key}.outcome");
    let evidence = directory.join(&filename);
    fs::copy(
        root.join("journal/original-retries").join(filename),
        &evidence,
    )
    .unwrap();
    let checkpoint = json!({
        "version":1,"settings":crate::settings::Settings::defaults("",4),
        "files":[{"id":id,"path":source,"name":"source.png","directory":root,"extension":".png","size":identity.size}],
        "states":{id.clone():"succeeded"},"modified":{},"identities":{id.clone():identity},
        "results":{id.clone():{"name":"source.png","status":"success","outputPath":output,
            "publicationId":key,"originalAction":"pending-review",
            "original":{"id":id,"fileId":id,"sourcePath":source,"outputPath":output,
                "status":"failed","message":"Move failed","reasons":[]}}}
    });
    let current = profile.join("batch-queue.json");
    let archive = profile.join(format!(
        "batch-queue.json.archived-{}.json",
        uuid::Uuid::new_v4()
    ));
    let bytes = serde_json::to_vec(&checkpoint).unwrap();
    fs::write(&current, &bytes).unwrap();
    fs::write(&archive, &bytes).unwrap();
    let boot = || {
        let service =
            crate::settings_commands::SettingsService::new(profile.clone(), String::new(), 4)
                .unwrap();
        crate::settings_commands::build_bootstrap(
            &service,
            env!("CARGO_PKG_VERSION"),
            false,
            &root.join("absent"),
        )
        .unwrap()
    };
    let history = boot();
    for row in [
        &history["previousResults"][0],
        &history["archivedQueues"][0]["results"][0],
    ] {
        assert_eq!(row["originalAction"], "moved");
        assert_eq!(row["original"]["status"], "moved");
        assert_eq!(
            row["original"]["destinationPath"],
            json!(completed.destination_path)
        );
        assert_eq!(row["original"]["id"], key);
    }
    assert_eq!(fs::read(&current).unwrap(), bytes);
    assert_eq!(fs::read(&archive).unwrap(), bytes);
    let mut later = checkpoint;
    later["results"][&id]["publicationId"] = uuid::Uuid::new_v4().to_string().into();
    fs::write(&current, serde_json::to_vec(&later).unwrap()).unwrap();
    assert_eq!(
        boot()["previousResults"][0]["original"]["status"],
        "blocked"
    );
    fs::write(evidence, b"untrusted").unwrap();
    assert_eq!(
        boot()["archivedQueues"][0]["results"][0]["original"]["status"],
        "blocked"
    );
    assert!(completed.destination_path.unwrap().is_file());
    fs::remove_dir_all(root).unwrap();
}
