use crate::{
    batch_coordinator::BatchCoordinator,
    drop_intake::DropState,
    original_action_retry::{RetryEntry, RetryIntent, RetryReceipt},
    original_move_coordinator::MoveRuntime,
    original_review_receipts::ReceiptRegistry,
    output_transaction::StagedOutput,
    pixel_conversion::ConvertedStage,
    source_identity::SourceSnapshot,
    thumbnail_commands::ThumbnailState,
};
use std::{
    fs,
    path::PathBuf,
    sync::{atomic::AtomicBool, mpsc, Arc},
};

fn fixture(
    intent: impl FnOnce(&std::path::Path) -> RetryIntent,
    verified: bool,
) -> (PathBuf, Arc<DropState>, String, MoveRuntime, RetryEntry) {
    let root = std::env::temp_dir().join(format!("jxl-action-retry-{}", uuid::Uuid::new_v4()));
    assert!(crate::recovered_registry::prepare_new_profile(&root).unwrap());
    let source = root.join("source.png");
    fs::write(&source, b"original source pixels").unwrap();
    let cancel = AtomicBool::new(false);
    let staged = StagedOutput::create(&root, &root.join("journal")).unwrap();
    staged
        .write_bounded(b"verified published output", 1024, &cancel)
        .unwrap();
    let output = staged.capture_after_encoding(&cancel).unwrap();
    let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
    let receipt = crate::output_commit::commit_png(
        ConvertedStage::fixture(staged, output, source.clone(), snapshot),
        &source,
        &root.join("output.jxl"),
        &cancel,
    )
    .unwrap();
    let catalog = Arc::new(DropState::default());
    let intake =
        crate::drop_intake::build_result(crate::catalog::discover(&[source], &[]), &catalog)
            .unwrap();
    let json = serde_json::to_value(intake).unwrap();
    let id = json["files"][0]["id"].as_str().unwrap().to_owned();
    let runtime = MoveRuntime::from_parts(
        Arc::new(BatchCoordinator::default()),
        catalog.clone(),
        ThumbnailState::default(),
        root.join("journal"),
    );
    // Fixture-only capability bypasses the encoder; retry must still use the
    // real identity checks, locks, transaction journals and filesystem actions.
    let receipt = if verified {
        RetryReceipt::Verified(crate::jpeg_batch::JpegReceipt::fixture(receipt).into())
    } else {
        RetryReceipt::Published(receipt)
    };
    let entry = RetryEntry {
        durable: false,
        receipt,
        intent: intent(&root),
        keep_if_not_smaller: false,
    };
    (root, catalog, id, runtime, entry)
}

/// Opt-in integration: the source and destination live in a disposable
/// Dropbox folder, while the authenticated journal is local app data.
#[test]
#[ignore = "requires an explicitly supplied disposable Dropbox folder"]
fn dropbox_saved_move_survives_metadata_only_drift() {
    use std::{os::windows::fs::FileTimesExt, time::{Duration, UNIX_EPOCH}};
    let id = uuid::Uuid::new_v4();
    let cloud = PathBuf::from(std::env::var_os("JXL_DROPBOX_TEST_ROOT").unwrap())
        .join(format!("jxl-drift-{id}"));
    let state = std::env::temp_dir().join(format!("jxl-drift-state-{id}"));
    fs::create_dir(&cloud).unwrap();
    assert!(crate::recovered_registry::prepare_new_profile(&state).unwrap());
    let source = cloud.join("source.png");
    let output = cloud.join("output.jxl");
    let original = b"disposable Dropbox source pixels";
    fs::write(&source, original).unwrap();
    std::thread::sleep(Duration::from_secs(6));
    let cancel = AtomicBool::new(false);
    let journal = state.join("journal");
    let drive_stage = crate::output_transaction::DriveStageBatch::create(&source).unwrap();
    let staged = drive_stage.create_stage(&cloud, &journal).unwrap();
    staged.write_bounded(b"disposable verified output", 1024, &cancel).unwrap();
    let output_identity = staged.capture_after_encoding(&cancel).unwrap();
    let source_identity = SourceSnapshot::capture(&source, &cancel).unwrap();
    let receipt = crate::output_commit::commit_png(
        ConvertedStage::fixture(staged, output_identity, source.clone(), source_identity),
        &source, &output, &cancel,
    ).unwrap();
    let original_identity = receipt.source_identity().clone();
    let destination = cloud.join("Originals").join("source.png");
    let key = crate::original_retry_store::id(&receipt).unwrap().to_owned();
    let registry = ReceiptRegistry::default();
    registry.insert_retry(id.to_string(), RetryReceipt::Published(receipt),
        RetryIntent::Move { destination: destination.clone(), prepare_subfolder: true }, false).unwrap();
    drop(registry);
    std::thread::sleep(Duration::from_millis(50));
    crate::original_move_transaction::LockWait::default().retry(&cancel, || {
        fs::OpenOptions::new().write(true).open(&source)?.set_times(
            fs::FileTimes::new().set_created(UNIX_EPOCH + Duration::from_secs(1_500_000_000)))
    }).unwrap();
    let live = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
    assert_ne!(live.changed, original_identity.changed);
    assert!(crate::source_identity::same_verified_output(&live, &original_identity));
    let catalog = Arc::new(DropState::default());
    let coordinator = Arc::new(BatchCoordinator::default());
    let runtime = MoveRuntime::from_parts(coordinator.clone(), catalog.clone(),
        ThumbnailState::default(), journal.clone());
    let decoder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin/djxl.exe");
    let result = crate::original_retry_service::RetryService {
        coordinator: &coordinator, catalog: &catalog, runtime: &runtime,
        journal: &journal, decoder: &decoder,
    }.run(&key, |_| true, |_| {}).unwrap();
    assert_eq!(result.status, "moved");
    assert!(!source.exists());
    assert_eq!(fs::read(&destination).unwrap(), original);
    assert_eq!(fs::read(&output).unwrap(), b"disposable verified output");
    drop(runtime);
    drop(coordinator);
    drop(catalog);
    drop(drive_stage);
    for path in [&cloud, &state] {
        crate::original_move_transaction::LockWait::default()
            .retry(&cancel, || fs::remove_dir_all(path)).unwrap();
    }
}

#[test]
fn retry_accepts_verbatim_catalog_paths_but_rejects_a_different_hard_link() {
    let (root, catalog, id, _, entry) = fixture(
        |root| RetryIntent::Move {
            destination: root.join("moved.png"),
            prepare_subfolder: false,
        },
        false,
    );
    let source = entry.receipt.commit().source_path();
    let cancel = AtomicBool::new(false);
    assert_eq!(catalog.resolve_id(&id).unwrap(), fs::canonicalize(source).unwrap());
    entry.restore_catalog(&id, &catalog, &cancel).unwrap();
    let alias = root.join("alias.png");
    fs::hard_link(source, &alias).unwrap();
    let intake = crate::drop_intake::build_result(
        crate::catalog::discover(&[alias], &[]),
        &catalog,
    ).unwrap();
    let json = serde_json::to_value(intake).unwrap();
    let alias_id = json["files"][0]["id"].as_str().unwrap();
    assert!(entry.restore_catalog(alias_id, &catalog, &cancel).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_unrelated_catalog_entry_does_not_block_a_move_retry() {
    tauri::async_runtime::block_on(async {
        let (root, catalog, id, runtime, entry) = fixture(
            |root| RetryIntent::Move {
                destination: root.join("Originals").join("source.png"),
                prepare_subfolder: true,
            },
            false,
        );
        let unrelated = root.join("unrelated.png");
        fs::write(&unrelated, b"unrelated").unwrap();
        crate::drop_intake::build_result(
            crate::catalog::discover(&[unrelated.clone()], &[]), &catalog,
        ).unwrap();
        fs::remove_file(unrelated).unwrap();
        let (send, _receive) = mpsc::channel();
        let result = entry.execute(&id, &runtime, &AtomicBool::new(false), &send).await.unwrap();
        assert_eq!(result.status, "moved");
        assert_eq!(fs::read(root.join("Originals").join("source.png")).unwrap(), b"original source pixels");
        assert!(!root.join("source.png").exists());
        fs::remove_dir_all(root).unwrap();
    });
}

#[test]
fn saved_move_retry_waits_for_a_temporary_lock_and_rechecks_the_publication() {
    use std::{os::windows::fs::OpenOptionsExt, thread, time::Duration};
    for changed in [false, true] {
        let (root, catalog, id, _, entry) = fixture(
            |root| RetryIntent::Move {
                destination: root.join("Originals").join("source.png"),
                prepare_subfolder: true,
            },
            false,
        );
        let coordinator = Arc::new(BatchCoordinator::default());
        let journal = root.join("journal");
        let decoder = root.join("djxl.exe");
        let runtime = MoveRuntime::from_parts(
            coordinator.clone(),
            catalog.clone(),
            ThumbnailState::default(),
            journal.clone(),
        );
        let registry = coordinator.review_receipts();
        registry.insert_retry(id.clone(), entry.receipt, entry.intent, false).unwrap();
        let source = root.join("source.png");
        let output = root.join("output.jxl");
        let locked = fs::OpenOptions::new().read(true).share_mode(0).open(&source).unwrap();
        let pending = crate::original_retry_store::list(&journal, &decoder, &registry)
            .unwrap().pop().unwrap();
        assert_eq!(pending.retry_storage, Some("saved"));
        assert_eq!(pending.retry_action, Some("move"));
        assert!(pending.message.contains("in use"), "{}", pending.message);
        if changed {
            fs::write(&output, b"changed publication").unwrap();
        }
        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(350));
            drop(locked);
        });
        let mut notices = Vec::new();
        let result = crate::original_retry_service::RetryService {
            coordinator: &coordinator,
            catalog: &catalog,
            runtime: &runtime,
            journal: &journal,
            decoder: &decoder,
        }.run(&pending.id, |_| true, |notice| notices.push(notice));
        release.join().unwrap();
        let destination = root.join("Originals").join("source.png");
        if changed {
            assert!(result.unwrap_err().contains("Output identity changed"));
            assert!(source.is_file());
            assert!(!destination.exists());
            assert!(notices.is_empty());
            let rows = crate::original_retry_store::list(&journal, &decoder, &registry).unwrap();
            assert_eq!(rows[0].retry_action, None);
        } else {
            let completed = result.unwrap();
            assert_eq!(completed.id, pending.id);
            assert_eq!(completed.file_id, id);
            assert_eq!(completed.status, "moved");
            assert_eq!(notices.len(), 1);
            assert_eq!(catalog.resolve_id(&id).unwrap(), destination);
            assert_eq!(fs::read(destination).unwrap(), b"original source pixels");
            assert_eq!(fs::read(output).unwrap(), b"verified published output");
            assert!(registry.get_retry(&id).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn collision_retry_preserves_intent_and_moves_without_reencoding() {
    tauri::async_runtime::block_on(async {
        let (root, catalog, id, runtime, entry) = fixture(
            |root| RetryIntent::Move {
                destination: root.join("Originals").join("renamed.png"),
                prepare_subfolder: true,
            },
            false,
        );
        let target = root.join("Originals").join("renamed.png");
        fs::create_dir(root.join("Originals")).unwrap();
        fs::write(&target, b"existing file").unwrap();
        let cancel = AtomicBool::new(false);
        let (send, _receive) = mpsc::channel();
        let registry = ReceiptRegistry::default();
        registry
            .insert_retry(id.clone(), entry.receipt, entry.intent, false)
            .unwrap();
        let pending = registry.get_retry(&id).unwrap();
        assert_eq!(
            registry.retry_entries().unwrap()[0]
                .destination_path
                .as_ref(),
            Some(&target)
        );
        assert!(pending
            .execute(&id, &runtime, &cancel, &send)
            .await
            .unwrap_err()
            .to_string()
            .contains("Destination exists"));
        assert_eq!(fs::read(&target).unwrap(), b"existing file");
        assert!(catalog.resolve_id(&id).is_ok());
        assert!(Arc::ptr_eq(&pending, &registry.get_retry(&id).unwrap()));
        fs::remove_file(&target).unwrap();
        let completed = pending
            .execute(&id, &runtime, &cancel, &send)
            .await
            .unwrap();
        registry.finish_retry(&id, &pending).unwrap();
        assert_eq!(completed.status, "moved");
        assert!(completed.retry_action.is_none());
        assert_eq!(catalog.resolve_id(&id).unwrap(), target);
        assert_eq!(fs::read(&target).unwrap(), b"original source pixels");
        assert_eq!(
            fs::read(&completed.output_path).unwrap(),
            b"verified published output"
        );
        assert!(registry.get_retry(&id).is_err());
        fs::remove_dir_all(root).unwrap();
    });
}

#[test]
fn delete_retry_after_reader_release_keeps_jxl_and_needs_strong_receipt() {
    tauri::async_runtime::block_on(async {
        let (root, catalog, id, runtime, entry) = fixture(|_| RetryIntent::Delete, true);
        let reader = catalog.begin_catalog_read(&id).unwrap();
        let (send, _) = mpsc::channel();
        let cancel = AtomicBool::new(false);
        assert!(entry.execute(&id, &runtime, &cancel, &send).await.is_err());
        assert!(entry.receipt.commit().source_path().is_file());
        drop(reader);
        assert_eq!(
            entry
                .execute(&id, &runtime, &cancel, &send)
                .await
                .unwrap()
                .status,
            "deleted"
        );
        assert!(!entry.receipt.commit().source_path().exists());
        assert_eq!(
            fs::read(&entry.receipt.commit().destination).unwrap(),
            b"verified published output"
        );
        assert!(entry.execute(&id, &runtime, &cancel, &send).await.is_err());
        fs::remove_dir_all(root).unwrap();
        let (root, _, _, _, entry) = fixture(|_| RetryIntent::Delete, false);
        assert!(entry.validate_intent().is_err());
        fs::remove_dir_all(root).unwrap();
    });
}

#[test]
fn recycle_spawn_failure_can_restore_exact_catalog_and_retry_but_not_changed_source() {
    tauri::async_runtime::block_on(async {
        let (root, catalog, id, runtime, entry) = fixture(
            |root| RetryIntent::Recycle {
                decoder: root.join("djxl.exe"),
            },
            true,
        );
        // Existing invalid executable passes availability but fails the real
        // helper spawn after the coordinator has invalidated its catalog lease.
        fs::write(root.join("remove-original.exe"), b"not an executable").unwrap();
        let cancel = AtomicBool::new(false);
        let (send, _) = mpsc::channel();
        assert!(entry.execute(&id, &runtime, &cancel, &send).await.is_err());
        assert!(catalog.resolve_id(&id).is_err());
        assert!(entry.receipt.commit().source_path().is_file());
        entry.restore_catalog(&id, &catalog, &cancel).unwrap();
        // An ordinary original must remain ordinary after restoration. A false
        // recovered binding would restrict this file and its aliases in later batches.
        assert!(catalog.resolve_bound(&id).unwrap().1.is_none());
        assert!(catalog.recovered_history().unwrap().is_empty());
        assert_eq!(
            catalog.resolve_id(&id).unwrap(),
            entry.receipt.commit().source_path()
        );
        assert!(entry.execute(&id, &runtime, &cancel, &send).await.is_err());
        assert!(catalog.resolve_id(&id).is_err());
        fs::write(entry.receipt.commit().source_path(), b"changed original").unwrap();
        assert!(entry.restore_catalog(&id, &catalog, &cancel).is_err());
        assert!(catalog.resolve_id(&id).is_err());
        assert_eq!(
            fs::read(&entry.receipt.commit().destination).unwrap(),
            b"verified published output"
        );
        fs::remove_dir_all(root).unwrap();
    });
}

#[test]
fn retry_restoration_preserves_genuine_recovery_and_rejects_catalog_conflicts() {
    let (root, catalog, id, _, entry) = fixture(|_| RetryIntent::Delete, true);
    let cancel = AtomicBool::new(false);
    let receipt = entry.receipt.commit();
    let invalidate = || {
        let lease = catalog
            .begin_catalog_mutation(&id, receipt.source_identity(), &cancel)
            .unwrap();
        lease.mark_source_action_attempt();
        drop(lease);
    };
    invalidate();
    catalog
        .register_recovered(
            &id,
            receipt.source_path(),
            &PathBuf::new(),
            &serde_json::to_value(receipt.source_identity()).unwrap(),
        )
        .unwrap();
    let history = catalog.recovered_history().unwrap();
    invalidate();
    // Even an unrelated active reader prevents registration.
    let other = root.join("other.png");
    fs::write(&other, b"unrelated").unwrap();
    let intake =
        crate::drop_intake::build_result(crate::catalog::discover(&[other], &[]), &catalog)
            .unwrap();
    let other_id = serde_json::to_value(intake).unwrap()["files"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reader = catalog.begin_catalog_read(&other_id).unwrap();
    assert!(entry.restore_catalog(&id, &catalog, &cancel).is_err());
    assert!(catalog.resolve_id(&id).is_err());
    drop(reader);
    assert!(entry
        .restore_catalog(&id, &catalog, &AtomicBool::new(true))
        .is_err());
    assert!(catalog.resolve_id(&id).is_err());
    entry.restore_catalog(&id, &catalog, &cancel).unwrap();
    assert_eq!(
        catalog.resolve_bound(&id).unwrap().1.as_ref(),
        Some(receipt.source_identity())
    );
    assert_eq!(catalog.recovered_history().unwrap(), history);
    invalidate();
    // Re-intake assigns the same path a fresh ID: retry must not steal it.
    crate::drop_intake::build_result(
        crate::catalog::discover(&[receipt.source_path().to_owned()], &[]),
        &catalog,
    )
    .unwrap();
    assert!(entry.restore_catalog(&id, &catalog, &cancel).is_err());
    assert!(catalog.resolve_id(&id).is_err());
    assert_eq!(catalog.recovered_history().unwrap(), history);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn all_retry_actions_refuse_changed_source_or_published_output_and_cancellation() {
    tauri::async_runtime::block_on(async {
        for action in ["move", "delete", "recycle"] {
            for changed in ["source", "output", "cancelled"] {
                let (root, _, id, runtime, entry) = fixture(
                    |root| match action {
                        "move" => RetryIntent::Move {
                            destination: root.join("moved.png"),
                            prepare_subfolder: false,
                        },
                        "delete" => RetryIntent::Delete,
                        _ => RetryIntent::Recycle {
                            decoder: root.join("djxl.exe"),
                        },
                    },
                    true,
                );
                let receipt = entry.receipt.commit();
                if changed == "source" {
                    fs::write(receipt.source_path(), b"altered source").unwrap();
                }
                if changed == "output" {
                    fs::write(&receipt.destination, b"altered JXL").unwrap();
                }
                let (send, receive) = mpsc::channel();
                assert!(
                    entry
                        .execute(
                            &id,
                            &runtime,
                            &AtomicBool::new(changed == "cancelled"),
                            &send
                        )
                        .await
                        .is_err(),
                    "{action}: {changed}"
                );
                assert!(receipt.source_path().is_file());
                assert!(receipt.destination.is_file());
                assert!(!root.join("moved.png").exists());
                assert!(receive.try_recv().is_err());
                fs::remove_dir_all(root).unwrap();
            }
        }
    });
}

#[test]
fn retry_registry_clears_session_handles_while_saved_evidence_survives() {
    let (root, _, id, _, entry) = fixture(
        |root| RetryIntent::Move {
            destination: root.join("moved.png"),
            prepare_subfolder: false,
        },
        false,
    );
    let registry = ReceiptRegistry::default();
    registry
        .insert_retry(id.clone(), entry.receipt, entry.intent, true)
        .unwrap();
    let pending = registry.get_retry(&id).unwrap();
    assert!(pending.keep_if_not_smaller);
    assert!(ReceiptRegistry::default().get_retry(&id).is_err());
    registry.clear().unwrap();
    assert!(registry.get_retry(&id).is_err());
    assert!(registry.finish_retry(&id, &pending).is_err());
    let saved = crate::original_retry_store::list(&root.join("journal"), &root.join("djxl.exe"), &registry).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].retry_storage,Some("restored"));
    assert!(!saved[0].keep_if_not_smaller);
    assert!(root.join("output.jxl").is_file());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn automatic_post_phase_retains_failed_move_and_delete_for_explicit_retry() {
    for delete in [false, true] {
        let (root, catalog, id, _, entry) = fixture(|_| RetryIntent::Delete, true);
        let RetryReceipt::Verified(verified) = entry.receipt else {
            unreachable!()
        };
        let coordinator = Arc::new(BatchCoordinator::default());
        let runtime = MoveRuntime::from_parts(
            coordinator.clone(),
            catalog.clone(),
            ThumbnailState::default(),
            root.join("journal"),
        );
        let reader = if delete {
            Some(catalog.begin_catalog_read(&id).unwrap())
        } else {
            None
        };
        let target = root.join("Originals").join("preserved.png");
        if !delete {
            fs::create_dir(root.join("Originals")).unwrap();
            fs::write(&target, b"occupied").unwrap();
        }
        let job = crate::original_auto_move::DeferredOriginalAction {
            delete,
            file_id: id.clone(),
            receipt: verified,
            destination: target.clone(),
            enabled: true,
            keep_if_not_smaller: false,
        };
        let worker = coordinator.clone();
        let worker_catalog = catalog.clone();
        let journal = root.join("journal");
        let (outcome_send, outcome_receive) = mpsc::channel();
        let batch = coordinator
            .start_action_for_test(move || {
                let runtime = MoveRuntime::from_parts(
                    worker.clone(),
                    worker_catalog,
                    ThumbnailState::default(),
                    journal.clone(),
                );
                let (send, _receive) = mpsc::channel();
                crate::original_auto_move::run_post_conversion(
                    &worker,
                    &runtime,
                    &journal,
                    vec![job],
                    &AtomicBool::new(false),
                    &send,
                    |_, outcome| {
                        outcome_send.send(outcome).unwrap();
                    },
                )
            })
            .unwrap();
        coordinator.drain(batch).unwrap();
        assert!(matches!(
            outcome_receive.recv().unwrap(),
            crate::original_auto_move::Outcome::Review(_)
        ));
        let registry = coordinator.review_receipts();
        let retry = registry.get_retry(&id).unwrap();
        assert_eq!(
            retry.intent.action(),
            if delete { "delete" } else { "move" }
        );
        drop(reader);
        if !delete {
            assert_eq!(fs::read(&target).unwrap(), b"occupied");
            fs::remove_file(&target).unwrap();
        }
        let (send, _receive) = mpsc::channel();
        let completed = tauri::async_runtime::block_on(retry.execute(
            &id,
            &runtime,
            &AtomicBool::new(false),
            &send,
        ))
        .unwrap();
        assert_eq!(completed.status, if delete { "deleted" } else { "moved" });
        registry.finish_retry(&id, &retry).unwrap();
        assert!(registry.retry_entries().unwrap().is_empty());
        assert_eq!(
            fs::read(root.join("output.jxl")).unwrap(),
            b"verified published output"
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
#[ignore = "Explicit integration check: recycles only a generated temporary fixture through the bundled no-UI helper"]
fn recycle_retry_completes_with_bundled_native_helper_after_spawn_failure() {
    tauri::async_runtime::block_on(async {
        let bundled = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin")
            .join("remove-original.exe");
        assert!(
            bundled.is_file(),
            "Build the bundled recycle helper before this explicit integration check"
        );
        let (root, catalog, id, runtime, entry) = fixture(
            |root| RetryIntent::Recycle {
                decoder: root.join("djxl.exe"),
            },
            true,
        );
        let helper = root.join("remove-original.exe");
        fs::write(&helper, b"not an executable").unwrap();
        let cancel = AtomicBool::new(false);
        let (send, _receive) = mpsc::channel();
        assert!(entry.execute(&id, &runtime, &cancel, &send).await.is_err());
        assert!(catalog.resolve_id(&id).is_err());
        entry.restore_catalog(&id, &catalog, &cancel).unwrap();
        fs::copy(bundled, &helper).unwrap();
        let completed = entry.execute(&id, &runtime, &cancel, &send).await.unwrap();
        assert_eq!(completed.status, "recycled");
        assert!(!entry.receipt.commit().source_path().exists());
        assert!(!completed.staging_path.unwrap().exists());
        assert_eq!(
            fs::read(&completed.output_path).unwrap(),
            b"verified published output"
        );
        assert!(entry.restore_catalog(&id, &catalog, &cancel).is_err());
        assert!(
            crate::recycle_native_review::enumerate(&root.join("journal"))
                .unwrap()
                .iter()
                .any(|item| item.disposition == "shell-returned-unverified")
        );
        fs::remove_dir_all(root).unwrap();
    });
}

#[path = "original_retry_restart_tests.rs"]
mod restart;
