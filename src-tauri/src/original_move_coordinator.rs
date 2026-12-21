//! Private original-move coordination. No IPC; call only on a blocking worker.
//! All app batches must use the supplied coordinator. IFF/metadata readers that
//! cannot be cancelled make lease acquisition fail closed. Recovery is review-only.
use crate::{
    batch_coordinator::BatchCoordinator,
    drop_intake::DropState,
    original_eligibility::Eligibility,
    original_move::Action,
    original_move_transaction::{self, LockWait, MovePoint},
    output_commit::CommitReceipt,
    thumbnail_commands::ThumbnailState,
};
use std::{
    cell::Cell,
    io,
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, Ordering}, mpsc::Sender, Arc},
};
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum MoveNotice {
    Warning {
        name: String,
        message: String,
    },
    #[serde(rename = "original-moved")]
    Moved {
        file_id: String,
        old_path: PathBuf,
        new_path: PathBuf,
    },
    #[serde(rename = "original-invalidated")]
    Invalidated { file_id: String },
}
#[derive(Debug)]
pub struct MoveResult {
    pub intent_path: PathBuf,
    pub notification_delivered: bool,
}
/// Read-only, untrusted journal inventory. Every item requires human review;
/// no entry grants approval, resumes a move, or changes a file.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveRecoveryEntry {
    pub id: String,
    pub disposition: &'static str,
    pub source_path: Option<PathBuf>,
    pub destination_path: Option<PathBuf>,
    pub output_path: Option<PathBuf>,
    pub issues: Vec<String>,
}

/// Only repeat preflight operations. The transaction owns the rename boundary.
pub(crate) async fn wait_for_access<T>(
    wait: &mut original_move_transaction::LockWait,
    cancel: &AtomicBool,
    mut operation: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Move cancelled"));
        }
        let error = match operation() {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        let Some(delay) = wait.delay(&error) else {
            return Err(error);
        };
        tokio::time::sleep(delay).await;
    }
}

/// Constructed only from the batch adapter to share its coordinator and
/// catalog. This is private plumbing, not an IPC or frontend command.
pub struct MoveRuntime {
    coordinator: Arc<BatchCoordinator>,
    catalog: Arc<DropState>,
    thumbnails: ThumbnailState,
    journal: PathBuf,
}
impl MoveRuntime {
    pub(crate) fn from_parts(
        coordinator: Arc<BatchCoordinator>,
        catalog: Arc<DropState>,
        thumbnails: ThumbnailState,
        journal: PathBuf,
    ) -> Self {
        Self {
            coordinator,
            catalog,
            thumbnails,
            journal,
        }
    }
    pub(crate) fn uses_coordinator(&self, coordinator: &BatchCoordinator) -> bool {
        std::ptr::eq(self.coordinator.as_ref(), coordinator)
    }
    pub(crate) fn from_batch_adapter(
        adapter: &crate::batch_adapter::BatchAdapter,
        thumbnails: ThumbnailState,
    ) -> Self {
        let (coordinator, catalog, journal) = adapter.move_dependencies();
        Self {
            coordinator,
            catalog,
            thumbnails,
            journal,
        }
    }
    pub fn review_inventory(&self) -> io::Result<Vec<MoveRecoveryEntry>> {
        Ok(crate::move_review::enumerate(&self.journal)?
            .into_iter()
            .map(|entry| {
                let disposition = if !entry.issues.is_empty() || entry.intent.is_none() {
                    "invalid-needs-review"
                } else if entry.completion.is_some() {
                    "completed-needs-review"
                } else {
                    "interrupted-needs-review"
                };
                let (source_path, destination_path, output_path) = entry
                    .intent
                    .map(|record| {
                        (
                            Some(record.source),
                            Some(record.destination),
                            Some(record.output),
                        )
                    })
                    .unwrap_or((None, None, None));
                MoveRecoveryEntry {
                    id: entry.id,
                    disposition,
                    source_path,
                    destination_path,
                    output_path,
                    issues: entry.issues,
                }
            })
            .collect())
    }
    /// Delete records are untrusted display data and are never auto-resumed.
    pub fn delete_review_inventory(&self) -> io::Result<Vec<crate::delete_review::DeleteReview>> {
        crate::delete_review::enumerate(&self.journal)
    }
    pub async fn move_protected(
        &self,
        file_id: &str,
        receipt: &CommitReceipt,
        policy: &crate::original_auto_move::AutomaticMovePolicy,
        cancel: &AtomicBool,
        notice: &Sender<MoveNotice>,
    ) -> io::Result<Option<PathBuf>> {
        let destination = policy.protected_destination(receipt.source_path())?;
        let mut wait = original_move_transaction::LockWait::default();
        let Some(eligibility) = wait_for_access(&mut wait, cancel, || {
            crate::original_eligibility::assess_protected_move(receipt, &destination, false, cancel)
        })
        .await?
        else {
            return Ok(None);
        };
        let _folders = wait_for_access(&mut wait, cancel, || {
            crate::original_auto_move::prepare_subfolder(receipt.source_path(), &destination)
        })
        .await?;
        // Avoid invalidating an unchanged catalog entry on an obvious collision.
        // The handle rename still enforces no replacement if a file appears later.
        if wait_for_access(&mut wait, cancel, || destination.try_exists()).await? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Protected destination already exists",
            ));
        }
        self.move_original(file_id, receipt, eligibility, &destination, cancel, notice)
            .await?;
        Ok(Some(destination))
    }

    pub async fn recycle_verified(
        &self,
        file_id: &str,
        verified: &crate::original_protection_evidence::AutomaticReceipt,
        bundled_decoder: &Path,
        keep_if_not_smaller: bool,
        cancel: &AtomicBool,
        notice: &Sender<MoveNotice>,
    ) -> io::Result<Option<PathBuf>> {
        let Some(eligibility) = crate::original_eligibility::assess_automatic_recycle(
            verified,
            keep_if_not_smaller,
            cancel,
        )?
        else {
            return Ok(None);
        };
        let receipt = verified.commit();
        let parent = receipt
            .source_path()
            .parent()
            .ok_or_else(|| io::Error::other("Source folder unavailable"))?;
        let helper = bundled_decoder.with_file_name("remove-original.exe");
        if !helper.is_absolute() || !helper.is_file() {
            return Err(io::Error::other("Bundled Recycle Bin helper unavailable"));
        }
        crate::recycle_native_protocol::recycle_coordinated(
            eligibility,
            receipt,
            parent,
            &self.journal,
            &helper,
            cancel,
            &self.coordinator,
            &self.catalog,
            &self.thumbnails,
            file_id,
            notice,
        )
        .await
        .map(Some)
    }

    pub(crate) async fn move_queued(
        &self,
        file_id: &str,
        receipt: &CommitReceipt,
        eligibility: Eligibility,
        destination: &Path,
        cancel: &AtomicBool,
        notice: &Sender<MoveNotice>,
    ) -> io::Result<MoveResult> {
        move_with_hook(
            &self.coordinator, &self.catalog, &self.thumbnails, file_id, receipt,
            eligibility, destination, &self.journal, cancel, notice,
            LockWait::immediate(), |_| Ok(()),
        ).await
    }

    pub async fn move_original(
        &self,
        file_id: &str,
        receipt: &CommitReceipt,
        eligibility: Eligibility,
        destination: &Path,
        cancel: &AtomicBool,
        notice: &Sender<MoveNotice>,
    ) -> io::Result<MoveResult> {
        move_original(
            &self.coordinator,
            &self.catalog,
            &self.thumbnails,
            file_id,
            receipt,
            eligibility,
            destination,
            &self.journal,
            cancel,
            notice,
        )
        .await
    }
    /// Private permanent delete. The approval must be for Delete and is never
    /// resumed automatically. Confirmed retries must supply fresh eligibility.
    pub async fn delete_original(
        &self,
        file_id: &str,
        receipt: &CommitReceipt,
        eligibility: Eligibility,
        cancel: &AtomicBool,
        notice: &Sender<MoveNotice>,
    ) -> io::Result<DeleteResult> {
        delete_with_hook(self, file_id, receipt, eligibility, cancel, notice, |_| {
            Ok(())
        })
        .await
    }
}
#[derive(Debug)]
pub struct DeleteResult {
    pub intent_path: PathBuf,
    pub notification_delivered: bool,
}
async fn delete_with_hook(
    runtime: &MoveRuntime,
    file_id: &str,
    receipt: &CommitReceipt,
    eligibility: Eligibility,
    cancel: &AtomicBool,
    notice: &Sender<MoveNotice>,
    mut hook: impl FnMut(crate::original_delete_transaction::DeletePoint) -> io::Result<()>,
) -> io::Result<DeleteResult> {
    use crate::original_delete_transaction::{self, DeletePoint};
    let _batch_gate = runtime.coordinator.lock_for_original_action()?;
    if eligibility.action() != Action::Delete || !eligibility.matches_receipt(receipt) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Delete approval does not match this conversion",
        ));
    }
    eligibility.revalidate(cancel)?;
    let aliases = runtime
        .catalog
        .discover_catalog_aliases(file_id, receipt.source_identity(), cancel)
        .map_err(io::Error::other)?;
    let mut guards = Vec::with_capacity(aliases.len());
    for id in &aliases {
        guards.push(
            runtime
                .thumbnails
                .quiesce(id)
                .await
                .map_err(io::Error::other)?,
        );
    }
    let lease = runtime
        .catalog
        .begin_catalog_mutation(file_id, receipt.source_identity(), cancel)
        .map_err(io::Error::other)?;
    if lease.aliases() != aliases {
        return Err(io::Error::other(
            "Catalog aliases changed during quiescence",
        ));
    }
    eligibility.revalidate(cancel)?;
    drop(eligibility);
    let attempted = Cell::new(false);
    let result =
        original_delete_transaction::delete_observed(receipt, &runtime.journal, cancel, |point| {
            if point == DeletePoint::BeforeDisposition {
                lease.mark_source_action_attempt();
                attempted.set(true);
            }
            hook(point)
        });
    let intent = match result {
        Ok(intent) => intent,
        Err(error) => {
            if attempted.get() {
                let invalidated = lease.invalidate_uncertain();
                drop(lease);
                drop(guards);
                let notified = notice
                    .send(MoveNotice::Invalidated {
                        file_id: file_id.to_owned(),
                    })
                    .is_ok();
                if invalidated.is_err() || !notified {
                    return Err(io::Error::other(format!(
                        "Delete requires review; catalog or notification failed: {error}"
                    )));
                }
            }
            return Err(error);
        }
    };
    if let Err(error) = lease.invalidate_uncertain() {
        drop(lease);
        drop(guards);
        let _ = notice.send(MoveNotice::Invalidated {
            file_id: file_id.to_owned(),
        });
        return Err(io::Error::other(format!(
            "Delete completed but catalog invalidation requires review: {error}"
        )));
    }
    drop(lease);
    drop(guards);
    let delivered = notice
        .send(MoveNotice::Invalidated {
            file_id: file_id.to_owned(),
        })
        .is_ok();
    Ok(DeleteResult {
        intent_path: intent,
        notification_delivered: delivered,
    })
}
/// The returned future is intentionally not an IPC handler; run it from a
/// dedicated blocking worker. All guards remain held through catalog update.
async fn move_original(
    coordinator: &BatchCoordinator,
    catalog: &DropState,
    thumbnails: &ThumbnailState,
    file_id: &str,
    receipt: &CommitReceipt,
    eligibility: Eligibility,
    destination: &Path,
    journal: &Path,
    cancel: &AtomicBool,
    notice: &Sender<MoveNotice>,
) -> io::Result<MoveResult> {
    move_with_hook(
        coordinator,
        catalog,
        thumbnails,
        file_id,
        receipt,
        eligibility,
        destination,
        journal,
        cancel,
        notice,
        LockWait::default(),
        |_| Ok(()),
    )
    .await
}
async fn move_with_hook(
    coordinator: &BatchCoordinator,
    catalog: &DropState,
    thumbnails: &ThumbnailState,
    file_id: &str,
    receipt: &CommitReceipt,
    eligibility: Eligibility,
    destination: &Path,
    journal: &Path,
    cancel: &AtomicBool,
    notice: &Sender<MoveNotice>,
    mut wait: LockWait,
    mut hook: impl FnMut(MovePoint) -> io::Result<()>,
) -> io::Result<MoveResult> {
    let _batch_gate = coordinator.lock_for_original_action()?;
    if eligibility.action() != Action::Move
        || !eligibility.matches_receipt(receipt)
        || eligibility.approved_destination() != Some(destination)
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Move approval does not match this conversion",
        ));
    }
    wait_for_access(&mut wait, cancel, || eligibility.revalidate(cancel)).await?;
    let live_source = eligibility.source_identity().clone();
    let aliases = catalog
        .discover_move_aliases(file_id, &live_source, cancel, &mut wait)?;
    let mut guards = Vec::with_capacity(aliases.len());
    for id in &aliases {
        guards.push(thumbnails.quiesce(id).await.map_err(io::Error::other)?);
    }
    let lease = catalog
        .wait_move_mutation(file_id, &live_source, cancel, &mut wait).await?;
    if lease.aliases() != aliases {
        return Err(io::Error::other(
            "Catalog aliases changed during quiescence",
        ));
    }
    wait_for_access(&mut wait, cancel, || eligibility.revalidate(cancel)).await?;
    drop(eligibility);
    let attempted = Cell::new(false);
    let result = original_move_transaction::move_from_live_source(
        receipt,
        &live_source,
        destination,
        journal,
        cancel,
        wait,
        |point| {
            if point == MovePoint::BeforeRename {
                lease.mark_source_action_attempt();
                attempted.set(true);
            }
            hook(point)
        },
    );
    let intent = match result {
        Ok(intent) => intent,
        Err(error) => {
            if attempted.get() {
                let invalidated = lease.invalidate_uncertain();
                drop(lease);
                drop(guards);
                let notified = notice
                    .send(MoveNotice::Invalidated {
                        file_id: file_id.to_owned(),
                    })
                    .is_ok();
                if invalidated.is_err() || !notified {
                    return Err(io::Error::other(format!(
                        "Move requires review; catalog or notification failed: {error}"
                    )));
                }
                // Once rename was attempted, never surface a queueable OS
                // error. The transaction already retried on its pinned handles.
                return Err(io::Error::other(error));
            }
            return Err(error);
        }
    };
    // Cancellation cannot undo a committed rename. Finish catalog verification.
    let _moved_identity = match lease.update_after_move(destination, &AtomicBool::new(false)) {
        Ok(identity) => identity,
        Err(error) => {
            let _ = lease.invalidate_uncertain();
            drop(lease);
            drop(guards);
            let _ = notice.send(MoveNotice::Invalidated {
                file_id: file_id.to_owned(),
            });
            return Err(io::Error::other(format!(
                "Move completed but catalog update requires review: {error}"
            )));
        }
    };
    drop(lease);
    drop(guards);
    #[cfg(feature = "experimental-batch")]
    if let Some(root) = journal.parent() {
        if let Err(error) = crate::saved_for_later::moved(root, receipt.source_path(), destination, &_moved_identity) {
            eprintln!("[JXL] Could not update Saved for later after move: {error}");
            let _ = notice.send(MoveNotice::Warning {
                name: "Saved for later".into(),
                message: format!(
                    "Original moved to {}. The saved list could not be updated. Add the moved file manually and forget the old entry.",
                    crate::drop_intake::display_path(destination)
                ),
            });
        }
    }
    let delivered = notice
        .send(MoveNotice::Moved {
            file_id: file_id.to_owned(),
            old_path: receipt.source_path().to_owned(),
            new_path: destination.to_owned(),
        })
        .is_ok();
    Ok(MoveResult {
        intent_path: intent,
        notification_delivered: delivered,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog,
        original_eligibility::{self, Policy, ReviewApproval},
        output_transaction::StagedOutput,
        pixel_conversion::ConvertedStage,
        source_identity::SourceSnapshot,
    };
    use std::{fs, sync::mpsc};
    fn fixture() -> (PathBuf, DropState, String, CommitReceipt) {
        fixture_with_stream(false)
    }
    fn fixture_with_stream(with_stream: bool) -> (PathBuf, DropState, String, CommitReceipt) {
        fixture_with_output(with_stream, b"verified output")
    }
    fn fixture_with_output(with_stream: bool, output: &[u8]) -> (PathBuf, DropState, String, CommitReceipt) {
        let root = std::env::temp_dir().join(format!("move-coordinate-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"original source pixels").unwrap();
        if with_stream {
            fs::write(format!("{}:extra", source.display()), b"stream data").unwrap();
        }
        let cancel = AtomicBool::new(false);
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        stage
            .write_bounded(output, 1024, &cancel)
            .unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = crate::output_commit::commit_png(
            ConvertedStage::fixture(stage, verified, source.clone(), snapshot),
            &source,
            &root.join("output.jxl"),
            &cancel,
        )
        .unwrap();
        let catalog = DropState::default();
        let result =
            crate::drop_intake::build_result(catalog::discover(&[source], &[]), &catalog).unwrap();
        let json = serde_json::to_value(result).unwrap();
        let id = json["files"][0]["id"].as_str().unwrap().to_owned();
        (root, catalog, id, receipt)
    }
    fn eligible(receipt: &CommitReceipt, destination: &Path) -> Eligibility {
        let cancel = AtomicBool::new(false);
        let approval = ReviewApproval::acknowledge_move(receipt, destination, true).unwrap();
        original_eligibility::assess(
            Some(receipt),
            Policy {
                action: Action::Move,
                keep_if_not_smaller: false,
            },
            Some(approval),
            &cancel,
        )
        .unwrap()
        .unwrap()
    }
    fn delete_eligible(receipt: &CommitReceipt) -> Eligibility {
        let approval = ReviewApproval::acknowledge(receipt, Action::Delete, true).unwrap();
        original_eligibility::assess(
            Some(receipt),
            Policy {
                action: Action::Delete,
                keep_if_not_smaller: false,
            },
            Some(approval),
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap()
    }
    fn runtime_for(root: &Path, catalog: &DropState) -> MoveRuntime {
        let paths = crate::batch_adapter::TrustedBatchPaths {
            checkpoint: root.join("checkpoint.json"),
            journal: root.join("journal"),
            scratch_root: root.to_owned(),
            reference_decoder: root.join("magick.exe"),
            encoder: root.join("cjxl.exe"),
            decoder: root.join("djxl.exe"),
            inspector: root.join("jxlinfo.exe"),
        };
        let adapter =
            crate::batch_adapter::BatchAdapter::new(Arc::new(catalog.catalog_view()), paths);
        MoveRuntime::from_batch_adapter(&adapter, ThumbnailState::default())
    }
    #[test]
    fn protected_move_respects_custom_names_cancellation_and_collisions() {
        let (root, catalog, id, receipt) = fixture();
        let runtime = runtime_for(&root, &catalog);
        let (send, _) = mpsc::channel();
        let mut settings =
            serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap();
        settings["protectedOriginalAction"] = "move".into();
        settings["protectedOriginalDestination"] = "custom".into();
        settings["protectedCustomSubfolder"] = "protected".into();
        settings["originalPrefix"] = "pre-".into();
        settings["originalSuffix"] = "-copy".into();
        settings["keepOriginalIfNotSmaller"] = false.into();
        let policy = crate::original_auto_move::AutomaticMovePolicy::from_settings(
            &crate::settings::Settings::parse(settings.clone()).unwrap(),
        )
        .unwrap();
        let dest = root.join("protected/pre-source-copy.png");
        let run = |cancel: bool| {
            tauri::async_runtime::block_on(runtime.move_protected(
                &id,
                &receipt,
                &policy,
                &AtomicBool::new(cancel),
                &send,
            ))
        };
        assert!(run(true).is_err());
        assert!(receipt.source_path().exists());
        fs::create_dir(dest.parent().unwrap()).unwrap();
        fs::write(&dest, b"occupied").unwrap();
        assert!(run(false).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"occupied");
        assert_eq!(
            fs::read(receipt.source_path()).unwrap(),
            b"original source pixels"
        );
        fs::remove_file(&dest).unwrap();
        assert_eq!(run(false).unwrap(), Some(dest.clone()));
        assert_eq!(fs::read(dest).unwrap(), b"original source pixels");
        assert!(!receipt.source_path().exists());
        settings["protectedOriginalDestination"] = "input".into();
        let input = crate::original_auto_move::AutomaticMovePolicy::from_settings(
            &crate::settings::Settings::parse(settings).unwrap(),
        )
        .unwrap();
        assert!(!input.moves_protected());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn protected_move_preserves_alternate_streams() {
        let (root, catalog, id, receipt) = fixture_with_stream(true);
        let runtime = runtime_for(&root, &catalog);
        let (send, _) = mpsc::channel();
        let mut settings = serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap();
        settings["protectedOriginalAction"] = "move".into();
        settings["keepOriginalIfNotSmaller"] = false.into();
        let policy = crate::original_auto_move::AutomaticMovePolicy::from_settings(
            &crate::settings::Settings::parse(settings).unwrap(),
        ).unwrap();
        let destination = tauri::async_runtime::block_on(runtime.move_protected(
            &id, &receipt, &policy, &AtomicBool::new(false), &send,
        )).unwrap().unwrap();
        assert_eq!(fs::read(format!("{}:extra", destination.display())).unwrap(), b"stream data");
        assert!(!receipt.source_path().exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recycle_requires_bundled_helper_and_unchanged_output() {
        let (root, catalog, id, receipt) = fixture();
        let runtime = runtime_for(&root, &catalog);
        let (send, receive) = mpsc::channel();
        let jpeg = crate::original_protection_evidence::AutomaticReceipt::from(crate::jpeg_batch::JpegReceipt::fixture(receipt));
        let run = || {
            tauri::async_runtime::block_on(runtime.recycle_verified(
                &id,
                &jpeg,
                &root.join("djxl.exe"),
                false,
                &AtomicBool::new(false),
                &send,
            ))
        };
        assert!(run()
            .unwrap_err()
            .to_string()
            .contains("helper unavailable"));
        fs::write(&jpeg.commit().destination, b"changed").unwrap();
        assert!(run()
            .unwrap_err()
            .to_string()
            .contains("Output identity changed"));
        assert!(catalog.resolve_id(&id).is_ok());
        assert!(receive.try_recv().is_err());
        assert_eq!(
            fs::read(jpeg.commit().source_path()).unwrap(),
            b"original source pixels"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn permanent_delete_preserves_output_and_records_review() {
        tauri::async_runtime::block_on(async {
            let (root, catalog, id, receipt) = fixture();
            let runtime = runtime_for(&root, &catalog);
            let (send, receive) = mpsc::channel();
            let reader = catalog.begin_catalog_read(&id).unwrap();
            assert!(runtime
                .delete_original(
                    &id,
                    &receipt,
                    delete_eligible(&receipt),
                    &AtomicBool::new(false),
                    &send
                )
                .await
                .is_err());
            assert!(receipt.source_path().is_file());
            drop(reader);
            let result = runtime
                .delete_original(
                    &id,
                    &receipt,
                    delete_eligible(&receipt),
                    &AtomicBool::new(false),
                    &send,
                )
                .await
                .unwrap();
            assert!(result.notification_delivered);
            assert!(!receipt.source_path().exists());
            assert_eq!(fs::read(&receipt.destination).unwrap(), b"verified output");
            assert!(catalog.resolve_id(&id).is_err());
            assert!(matches!(
                receive.try_recv().unwrap(),
                MoveNotice::Invalidated { .. }
            ));
            let review = runtime.delete_review_inventory().unwrap();
            assert_eq!(review.len(), 1);
            assert_eq!(review[0].disposition, "completed-needs-review");
            assert!(result.intent_path.is_file());
            fs::remove_dir_all(root).unwrap();
        });
    }
    #[test]
    fn interrupted_delete_is_never_resumed_and_output_survives() {
        for point in [
            crate::original_delete_transaction::DeletePoint::BeforeDisposition,
            crate::original_delete_transaction::DeletePoint::AfterDisposition,
        ] {
            tauri::async_runtime::block_on(async {
                let (root, catalog, id, receipt) = fixture();
                let runtime = runtime_for(&root, &catalog);
                let (send, receive) = mpsc::channel();
                let result = delete_with_hook(
                    &runtime,
                    &id,
                    &receipt,
                    delete_eligible(&receipt),
                    &AtomicBool::new(false),
                    &send,
                    |where_| {
                        if where_ == point {
                            Err(io::Error::other("simulated interruption"))
                        } else {
                            Ok(())
                        }
                    },
                )
                .await;
                assert!(result.is_err());
                assert_eq!(fs::read(&receipt.destination).unwrap(), b"verified output");
                assert_eq!(
                    receipt.source_path().exists(),
                    point == crate::original_delete_transaction::DeletePoint::BeforeDisposition
                );
                assert!(catalog.resolve_id(&id).is_err());
                assert!(matches!(
                    receive.try_recv().unwrap(),
                    MoveNotice::Invalidated { .. }
                ));
                let review = runtime.delete_review_inventory().unwrap();
                assert_eq!(review.len(), 1);
                assert_eq!(review[0].disposition, "interrupted-needs-review");
                assert_eq!(
                    receipt.source_path().exists(),
                    point == crate::original_delete_transaction::DeletePoint::BeforeDisposition
                );
                fs::remove_dir_all(root).unwrap();
            });
        }
    }
    #[test]
    fn delete_refuses_multiple_links_without_touching_either_name() {
        tauri::async_runtime::block_on(async {
            let root =
                std::env::temp_dir().join(format!("jxl-delete-links-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let source = root.join("source.png");
            let alias = root.join("alias.png");
            fs::write(&source, b"original source").unwrap();
            fs::hard_link(&source, &alias).unwrap();
            let cancel = AtomicBool::new(false);
            let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
            stage.write_bounded(b"output", 1024, &cancel).unwrap();
            let verified = stage.capture_after_encoding(&cancel).unwrap();
            let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
            let receipt = crate::output_commit::commit_png(
                ConvertedStage::fixture(stage, verified, source.clone(), snapshot),
                &source,
                &root.join("output.jxl"),
                &cancel,
            )
            .unwrap();
            let catalog = DropState::default();
            let intake = crate::drop_intake::build_result(
                catalog::discover(&[source.clone(), alias.clone()], &[]),
                &catalog,
            )
            .unwrap();
            let value = serde_json::to_value(intake).unwrap();
            let id = value["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["name"] == "source.png")
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned();
            let runtime = runtime_for(&root, &catalog);
            let (send, _receive) = mpsc::channel();
            assert!(runtime
                .delete_original(&id, &receipt, delete_eligible(&receipt), &cancel, &send)
                .await
                .is_err());
            assert_eq!(fs::read(&source).unwrap(), b"original source");
            assert_eq!(fs::read(&alias).unwrap(), b"original source");
            assert!(receipt.destination.is_file());
            assert!(runtime.delete_review_inventory().unwrap().is_empty());
            fs::remove_dir_all(root).unwrap();
        });
    }
    #[test]
    fn move_rebinds_change_time_only_and_keeps_conversion_evidence() {
        use std::{
            os::windows::fs::FileTimesExt,
            time::{Duration, UNIX_EPOCH},
        };
        let (root, catalog, id, receipt) = fixture();
        let destination = root.join("moved.png");
        let cancel = AtomicBool::new(false);
        let approval = ReviewApproval::acknowledge_move(&receipt, &destination, true).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        fs::File::options()
            .write(true)
            .open(receipt.source_path())
            .unwrap()
            .set_times(
                fs::FileTimes::new().set_created(UNIX_EPOCH + Duration::from_secs(1_500_000_000)),
            )
            .unwrap();
        let live = SourceSnapshot::capture(receipt.source_path(), &cancel)
            .unwrap()
            .identity;
        assert_ne!(live.changed, receipt.source_identity().changed);
        assert!(
            original_eligibility::assess_strict_retry(&receipt, &root, false, &cancel).is_err()
        );
        for action in [Action::Delete, Action::Recycle, Action::Archive] {
            let removal = if action == Action::Recycle {
                ReviewApproval::acknowledge_recycle(&receipt, &root, true)
            } else {
                ReviewApproval::acknowledge(&receipt, action, true)
            }
            .unwrap();
            assert!(original_eligibility::assess(
                Some(&receipt),
                Policy {
                    action,
                    keep_if_not_smaller: false
                },
                Some(removal),
                &cancel,
            )
            .is_err());
        }
        let manual = original_eligibility::assess(
            Some(&receipt),
            Policy {
                action: Action::Move,
                keep_if_not_smaller: false,
            },
            Some(approval),
            &cancel,
        )
        .unwrap()
        .unwrap();
        assert!(manual.matches_receipt(&receipt));
        assert_eq!(manual.source_identity(), &live);
        drop(manual);
        let candidate =
            original_eligibility::assess_protected_move(&receipt, &destination, false, &cancel)
                .unwrap()
                .unwrap();
        let (send, _receive) = mpsc::channel();
        let result = tauri::async_runtime::block_on(runtime_for(&root, &catalog).move_original(
            &id,
            &receipt,
            candidate,
            &destination,
            &cancel,
            &send,
        ))
        .unwrap();
        assert_eq!(catalog.resolve_id(&id).unwrap(), destination);
        assert_eq!(fs::read(&destination).unwrap(), b"original source pixels");
        use crate::original_move_recovery::{assess, ExpectedMove, Observation};
        let reviews = crate::move_review::enumerate(&root.join("journal")).unwrap();
        assert_eq!(reviews.len(), 1);
        assert!(reviews[0].issues.is_empty());
        assert!(reviews[0].completion.is_some());
        let expected = ExpectedMove {
            id: &reviews[0].id,
            source: receipt.source_path(),
            destination: &destination,
            output: &receipt.destination,
            source_identity: receipt.source_identity(),
            output_identity: receipt.output_identity(),
        };
        assert_eq!(
            assess(&result.intent_path, &expected, &cancel),
            Observation::AfterMove
        );
        let wrong_record = ExpectedMove {
            source_identity: &live,
            ..expected
        };
        assert_eq!(
            assess(&result.intent_path, &wrong_record, &cancel),
            Observation::Uncertain
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "experimental-batch")]
    #[test]
    fn saved_list_failure_warns_and_still_reports_a_committed_move() {
        let (root, catalog, id, receipt) = fixture();
        let dest = root.join("moved.png");
        let dir = root.join("saved-for-later-v1");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("entries"), b"invalid").unwrap();
        let (send, receive) = mpsc::channel();
        let result = tauri::async_runtime::block_on(move_original(
            &BatchCoordinator::default(), &catalog, &ThumbnailState::default(),
            &id, &receipt, eligible(&receipt, &dest), &dest, &root.join("journal"),
            &AtomicBool::new(false), &send,
        )).unwrap();
        assert!(result.notification_delivered);
        assert!(matches!(receive.try_recv().unwrap(), MoveNotice::Warning { message, .. }
            if message.contains("moved.png") && message.contains("manually")));
        assert!(matches!(receive.try_recv().unwrap(), MoveNotice::Moved { new_path, .. } if new_path == dest));
        assert_eq!(catalog.resolve_id(&id).unwrap(), dest);
        assert_eq!(fs::read(dir.join("entries")).unwrap(), b"invalid");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn verified_move_updates_catalog_and_notifies() {
        tauri::async_runtime::block_on(async {
            let (root, catalog, id, receipt) = fixture();
            let dest = root.join("moved.png");
            let (send, receive) = mpsc::channel();
            let result = move_original(
                &BatchCoordinator::default(),
                &catalog,
                &ThumbnailState::default(),
                &id,
                &receipt,
                eligible(&receipt, &dest),
                &dest,
                &root.join("journal"),
                &AtomicBool::new(false),
                &send,
            )
            .await
            .unwrap();
            assert!(result.notification_delivered);
            assert!(result.intent_path.is_file());
            assert_eq!(fs::read(&dest).unwrap(), b"original source pixels");
            assert!(!receipt.source_path().exists());
            assert_eq!(catalog.resolve_id(&id).unwrap(), dest);
            assert!(
                matches!(receive.try_recv().unwrap(),MoveNotice::Moved{file_id,..} if file_id==id)
            );
            let reviews = crate::move_review::enumerate(&root.join("journal")).unwrap();
            assert_eq!(reviews.len(), 1);
            assert!(reviews[0].completion.is_some());
            fs::remove_dir_all(root).unwrap();
        });
    }
    #[test]
    fn active_reader_and_collision_fail_closed() {
        tauri::async_runtime::block_on(async {
            let (root, catalog, id, receipt) = fixture();
            let dest = root.join("moved.png");
            let (send, receive) = mpsc::channel();
            let unapproved = root.join("unapproved.png");
            assert!(move_original(
                &BatchCoordinator::default(),
                &catalog,
                &ThumbnailState::default(),
                &id,
                &receipt,
                eligible(&receipt, &dest),
                &unapproved,
                &root.join("journal"),
                &AtomicBool::new(false),
                &send
            )
            .await
            .is_err());
            assert!(receipt.source_path().is_file());
            let (_path, reader) = catalog.begin_catalog_read(&id).unwrap();
            assert!(move_original(
                &BatchCoordinator::default(),
                &catalog,
                &ThumbnailState::default(),
                &id,
                &receipt,
                eligible(&receipt, &dest),
                &dest,
                &root.join("journal"),
                &AtomicBool::new(true),
                &send
            )
            .await
            .is_err());
            assert!(receipt.source_path().is_file());
            drop(reader);
            fs::write(&dest, b"occupied").unwrap();
            assert!(move_original(
                &BatchCoordinator::default(),
                &catalog,
                &ThumbnailState::default(),
                &id,
                &receipt,
                eligible(&receipt, &dest),
                &dest,
                &root.join("journal"),
                &AtomicBool::new(false),
                &send
            )
            .await
            .is_err());
            assert_eq!(fs::read(&dest).unwrap(), b"occupied");
            assert!(receipt.source_path().is_file());
            assert!(catalog.resolve_id(&id).is_err());
            assert!(matches!(
                receive.try_recv().unwrap(),
                MoveNotice::Invalidated { .. }
            ));
            fs::remove_dir_all(root).unwrap();
        });
    }
    #[test]
    fn cancelling_protected_move_during_output_lock_preserves_catalog_and_files() {
        use std::os::windows::fs::OpenOptionsExt;
        tauri::async_runtime::block_on(async {
            let (root, catalog, id, receipt) = fixture();
            let runtime = runtime_for(&root, &catalog);
            let (send, receive) = mpsc::channel();
            let mut settings =
                serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap();
            settings["protectedOriginalAction"] = "move".into();
            let policy = crate::original_auto_move::AutomaticMovePolicy::from_settings(
                &crate::settings::Settings::parse(settings).unwrap(),
            )
            .unwrap();
            let lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&receipt.destination)
                .unwrap();
            let cancel = AtomicBool::new(false);
            let movement = runtime.move_protected(&id, &receipt, &policy, &cancel, &send);
            let interrupt = async {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                cancel.store(true, Ordering::Release);
            };
            let (result, ()) = tokio::join!(movement, interrupt);
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
            drop(lock);
            assert!(runtime.review_inventory().unwrap().is_empty());
            assert!(!receipt.mutation_possible.load(Ordering::Acquire));
            assert!(receive.try_recv().is_err());
            assert_eq!(
                fs::read(catalog.resolve_id(&id).unwrap()).unwrap(),
                b"original source pixels"
            );
            assert_eq!(fs::read(&receipt.destination).unwrap(), b"verified output");
            fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn protected_move_waits_for_catalog_readers_and_blocks_new_ones() {
        tauri::async_runtime::block_on(async {
            let output = b"verified output larger than the original source pixels";
            let (root, catalog, id, receipt) = fixture_with_output(false, output);
            let runtime = runtime_for(&root, &catalog);
            let (send, _) = mpsc::channel();
            let mut settings = serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap();
            settings["protectedOriginalAction"] = "move".into();
            settings["keepOriginalIfNotSmaller"] = true.into();
            let policy = crate::original_auto_move::AutomaticMovePolicy::from_settings(
                &crate::settings::Settings::parse(settings).unwrap(),
            ).unwrap();
            let (_path, reader) = catalog.begin_catalog_read(&id).unwrap();
            let cancel = AtomicBool::new(false);
            let movement = runtime.move_protected(&id, &receipt, &policy, &cancel, &send);
            let release = async {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                assert!(catalog.begin_catalog_read(&id).is_err(), "new readers must wait for the move");
                drop(reader);
            };
            let (result, ()) = tokio::join!(movement, release);
            let destination = result.unwrap().expect("configured move should run");
            assert!(destination.is_file());
            assert!(!receipt.source_path().exists());
            assert_eq!(fs::read(&receipt.destination).unwrap(), output);
            fs::remove_dir_all(root).unwrap();
        });
    }
    #[test]
    fn cancelling_a_move_while_readers_are_active_releases_the_catalog() {
        tauri::async_runtime::block_on(async {
            let (root, catalog, id, receipt) = fixture();
            let runtime = runtime_for(&root, &catalog);
            let (send, _) = mpsc::channel();
            let mut settings = serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap();
            settings["protectedOriginalAction"] = "move".into();
            let policy = crate::original_auto_move::AutomaticMovePolicy::from_settings(
                &crate::settings::Settings::parse(settings).unwrap(),
            ).unwrap();
            let (_path, reader) = catalog.begin_catalog_read(&id).unwrap();
            let cancel = AtomicBool::new(false);
            let movement = runtime.move_protected(&id, &receipt, &policy, &cancel, &send);
            let interrupt = async {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                cancel.store(true, std::sync::atomic::Ordering::Release);
            };
            let (result, ()) = tokio::join!(movement, interrupt);
            assert!(result.is_err());
            assert!(receipt.source_path().is_file());
            assert!(receipt.destination.is_file());
            drop(reader);
            assert!(catalog.begin_catalog_read(&id).is_ok());
            fs::remove_dir_all(root).unwrap();
        });
    }
    #[test]
    fn cancellation_after_rename_finishes_catalog_update_once() {
        tauri::async_runtime::block_on(async {
            let (root, catalog, id, receipt) = fixture();
            let dest = root.join("moved.png");
            let (send, receive) = mpsc::channel();
            let cancel = AtomicBool::new(false);
            move_with_hook(
                &BatchCoordinator::default(),
                &catalog,
                &ThumbnailState::default(),
                &id,
                &receipt,
                eligible(&receipt, &dest),
                &dest,
                &root.join("journal"),
                &cancel,
                &send,
                LockWait::default(),
                |point| {
                    if point == MovePoint::AfterRename {
                        cancel.store(true, Ordering::Release);
                    }
                    Ok(())
                },
            )
            .await
            .unwrap();
            assert!(cancel.load(Ordering::Acquire));
            assert!(receipt.mutation_possible.load(Ordering::Acquire));
            assert_eq!(catalog.resolve_id(&id).unwrap(), dest);
            assert_eq!(fs::read(&dest).unwrap(), b"original source pixels");
            assert_eq!(fs::read(&receipt.destination).unwrap(), b"verified output");
            assert!(matches!(
                receive.try_recv().unwrap(),
                MoveNotice::Moved { .. }
            ));
            assert!(receive.try_recv().is_err());
            fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn interruption_after_rename_invalidates_and_leaves_review_record() {
        tauri::async_runtime::block_on(async {
            let (root, catalog, id, receipt) = fixture();
            let dest = root.join("moved.png");
            let (send, receive) = mpsc::channel();
            let result = move_with_hook(
                &BatchCoordinator::default(),
                &catalog,
                &ThumbnailState::default(),
                &id,
                &receipt,
                eligible(&receipt, &dest),
                &dest,
                &root.join("journal"),
                &AtomicBool::new(false),
                &send,
                LockWait::immediate(),
                |point| {
                    if point == MovePoint::AfterRename {
                        Err(io::Error::from_raw_os_error(32))
                    } else {
                        Ok(())
                    }
                },
            )
            .await;
            let error = result.unwrap_err();
            assert_eq!(error.raw_os_error(), None);
            assert_ne!(error.kind(), io::ErrorKind::WouldBlock);
            assert!(receipt.mutation_possible.load(Ordering::Acquire));
            assert_eq!(fs::read(&dest).unwrap(), b"original source pixels");
            assert!(receipt.destination.is_file());
            assert!(catalog.resolve_id(&id).is_err());
            assert!(matches!(
                receive.try_recv().unwrap(),
                MoveNotice::Invalidated { .. }
            ));
            let reviews = crate::move_review::enumerate(&root.join("journal")).unwrap();
            assert_eq!(reviews.len(), 1);
            assert!(reviews[0].intent.is_some());
            assert!(reviews[0].completion.is_none());
            fs::remove_dir_all(root).unwrap();
        });
    }
    #[test]
    fn runtime_uses_batch_adapter_gate_and_recovers_only_for_review() {
        tauri::async_runtime::block_on(async {
            let (root, catalog, id, receipt) = fixture();
            let paths = crate::batch_adapter::TrustedBatchPaths {
                checkpoint: root.join("checkpoint.json"),
                journal: root.join("journal"),
                scratch_root: root.clone(),
                reference_decoder: root.join("magick.exe"),
                encoder: root.join("cjxl.exe"),
                decoder: root.join("djxl.exe"),
                inspector: root.join("jxlinfo.exe"),
            };
            let adapter =
                crate::batch_adapter::BatchAdapter::new(Arc::new(catalog.catalog_view()), paths);
            let runtime = MoveRuntime::from_batch_adapter(&adapter, ThumbnailState::default());
            let (shared, _, _) = adapter.move_dependencies();
            assert!(Arc::ptr_eq(&runtime.coordinator, &shared));
            let dest = root.join("moved.png");
            let (send, receive) = mpsc::channel();
            let result = move_with_hook(
                &runtime.coordinator,
                &runtime.catalog,
                &runtime.thumbnails,
                &id,
                &receipt,
                eligible(&receipt, &dest),
                &dest,
                &runtime.journal,
                &AtomicBool::new(false),
                &send,
                LockWait::default(),
                |point| {
                    if point == MovePoint::AfterRename {
                        Err(io::Error::other("simulated crash"))
                    } else {
                        Ok(())
                    }
                },
            )
            .await;
            assert!(result.is_err());
            let event = receive.try_recv().unwrap();
            assert_eq!(
                serde_json::to_value(event).unwrap(),
                serde_json::json!({"type":"original-invalidated","fileId":id})
            );
            let reopened = MoveRuntime::from_batch_adapter(&adapter, ThumbnailState::default());
            let inventory = reopened.review_inventory().unwrap();
            assert_eq!(inventory.len(), 1);
            assert_eq!(inventory[0].disposition, "interrupted-needs-review");
            assert_eq!(fs::read(&dest).unwrap(), b"original source pixels");
            assert!(receipt.destination.is_file());
            assert!(catalog.resolve_id(&id).is_err());
            fs::remove_dir_all(root).unwrap();

            let (root, catalog, id, receipt) = fixture();
            let paths = crate::batch_adapter::TrustedBatchPaths {
                checkpoint: root.join("checkpoint.json"),
                journal: root.join("journal"),
                scratch_root: root.clone(),
                reference_decoder: root.join("magick.exe"),
                encoder: root.join("cjxl.exe"),
                decoder: root.join("djxl.exe"),
                inspector: root.join("jxlinfo.exe"),
            };
            let adapter =
                crate::batch_adapter::BatchAdapter::new(Arc::new(catalog.catalog_view()), paths);
            let runtime = MoveRuntime::from_batch_adapter(&adapter, ThumbnailState::default());
            let dest = root.join("moved.png");
            let (send, receive) = mpsc::channel();
            runtime
                .move_original(
                    &id,
                    &receipt,
                    eligible(&receipt, &dest),
                    &dest,
                    &AtomicBool::new(false),
                    &send,
                )
                .await
                .unwrap();
            let event = serde_json::to_value(receive.try_recv().unwrap()).unwrap();
            assert_eq!(event["type"], "original-moved");
            assert_eq!(event["fileId"], id);
            assert_eq!(event["newPath"], dest.to_str().unwrap());
            let inventory = runtime.review_inventory().unwrap();
            assert_eq!(inventory.len(), 1);
            assert_eq!(inventory[0].disposition, "completed-needs-review");
            assert_eq!(fs::read(&dest).unwrap(), b"original source pixels");
            assert!(receipt.destination.is_file());
            fs::remove_dir_all(root).unwrap();
        });
    }
    #[test]
    fn running_thumbnail_is_quiesced_before_move() {
        tauri::async_runtime::block_on(async {
            let (root, catalog, id, receipt) = fixture();
            let dest = root.join("moved.png");
            let thumbnails = ThumbnailState::default();
            let held = thumbnails.hold_for_test(&id).await.unwrap();
            let (send, _) = mpsc::channel();
            let coordinator = BatchCoordinator::default();
            let cancel = AtomicBool::new(false);
            let journal = root.join("journal");
            let movement = move_original(
                &coordinator,
                &catalog,
                &thumbnails,
                &id,
                &receipt,
                eligible(&receipt, &dest),
                &dest,
                &journal,
                &cancel,
                &send,
            );
            let release = async {
                tokio::task::yield_now().await;
                drop(held);
            };
            let (result, _) = tokio::join!(movement, release);
            assert!(!result.unwrap().notification_delivered);
            assert_eq!(fs::read(&dest).unwrap(), b"original source pixels");
            fs::remove_dir_all(root).unwrap();
        });
    }
}
