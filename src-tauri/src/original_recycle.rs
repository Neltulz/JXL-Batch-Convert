//! Private recycle staging intent. This module never moves, deletes or recycles
//! a file. A durable record is review-only, not permission to resume an action.
//! Restore after any future approved recycle will return to the staging folder.
use crate::{
    original_eligibility::Eligibility,
    original_move::Action,
    output_commit::{journal_io::LockedDirectory, CommitReceipt},
    source_identity::SourceIdentity,
};
use serde::Serialize;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecycleIntent<'a> {
    version: u8,
    id: &'a str,
    phase: &'static str,
    source: &'a Path,
    output: &'a Path,
    staging: &'a Path,
    source_identity: &'a SourceIdentity,
    output_identity: &'a SourceIdentity,
    restore_location: &'static str,
}

/// Holds the checked eligibility and staging directory while the intent is
/// reviewed. Dropping this object never resumes or performs an action.
pub struct PreparedRecycle {
    pub record_path: PathBuf,
    pub staging_path: PathBuf,
    _eligibility: Eligibility,
    _staging: LockedDirectory,
}

/// A backend must operate on this already verified handle, never reopen a path.
/// No Windows shell implementation is supplied: the shell's path-only API
/// cannot currently satisfy this contract.
pub trait HandleHandoff {
    fn handoff(&self, staged: &std::fs::File) -> io::Result<()>;
}

fn write_marker(
    journal: &LockedDirectory,
    directory: &Path,
    prefix: &str,
    phase: &str,
    intent: &Path,
    staging: &Path,
    identity: &SourceIdentity,
) -> io::Result<PathBuf> {
    let path = directory.join(format!("recycle-{prefix}-{}.json", uuid::Uuid::new_v4()));
    let value = serde_json::json!({"version":1,"phase":phase,"intent":intent,"staging":staging,"sourceIdentity":identity,"restoreLocation":"staging"});
    let bytes = serde_json::to_vec(&value).map_err(io::Error::other)?;
    if bytes.len() > 128 * 1024 {
        return Err(io::Error::other("Recycle staging record too large"));
    }
    let mut file = journal.create_new(&path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    Ok(path)
}

/// Stage a reviewed source after batch and preview reads are excluded. The
/// returned marker records only that the injected handoff returned successfully;
/// it does not assert that Windows recycled anything. No recovery is automatic.
pub async fn stage_and_handoff(
    prepared: PreparedRecycle,
    receipt: &CommitReceipt,
    coordinator: &crate::batch_coordinator::BatchCoordinator,
    catalog: &crate::drop_intake::DropState,
    thumbnails: &crate::thumbnail_commands::ThumbnailState,
    file_id: &str,
    journal_dir: &Path,
    backend: &impl HandleHandoff,
    cancel: &AtomicBool,
) -> io::Result<PathBuf> {
    use crate::{
        original_move_transaction::{self, MovePoint},
        source_identity::{same_verified_output, SourceSnapshot},
    };
    use std::cell::Cell;
    let _batch_gate = coordinator.lock_for_original_action()?;
    if !prepared._eligibility.matches_receipt(receipt)
        || prepared._eligibility.action() != Action::Recycle
        || prepared.record_path.parent() != Some(journal_dir)
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Recycle approval does not match conversion",
        ));
    }
    prepared._eligibility.revalidate(cancel)?;
    let aliases = catalog
        .discover_catalog_aliases(file_id, receipt.source_identity(), cancel)
        .map_err(io::Error::other)?;
    let mut thumbnail_guards = Vec::with_capacity(aliases.len());
    for id in &aliases {
        thumbnail_guards.push(thumbnails.quiesce(id).await.map_err(io::Error::other)?);
    }
    let lease = catalog
        .begin_catalog_mutation(file_id, receipt.source_identity(), cancel)
        .map_err(io::Error::other)?;
    if lease.aliases() != aliases {
        return Err(io::Error::other(
            "Catalog aliases changed during quiescence",
        ));
    }
    prepared._eligibility.revalidate(cancel)?;
    let PreparedRecycle {
        record_path,
        staging_path,
        _eligibility,
        _staging,
    } = prepared;
    drop(_eligibility);
    let attempted = Cell::new(false);
    let conversion_journal = receipt
        .intent_path
        .parent()
        .ok_or_else(|| io::Error::other("Conversion journal unavailable"))?;
    let moved = original_move_transaction::move_from_receipt_observed(
        receipt,
        &staging_path,
        conversion_journal,
        cancel,
        |point| {
            if point == MovePoint::BeforeRename {
                lease.mark_source_action_attempt();
                attempted.set(true);
            }
            Ok(())
        },
    );
    if let Err(error) = moved {
        if attempted.get() {
            lease.invalidate_uncertain().map_err(io::Error::other)?;
        }
        return Err(error);
    }
    // The original path has changed; prevent any later queue read from using it.
    lease.invalidate_uncertain().map_err(io::Error::other)?;
    let staged = SourceSnapshot::capture(&staging_path, cancel)?;
    if !same_verified_output(&staged.identity, receipt.source_identity()) {
        return Err(io::Error::other(
            "Staged identity changed; review retained records",
        ));
    }
    let staged_pin = staged.pin_read_only(cancel)?;
    let output = SourceSnapshot::capture(&receipt.destination, cancel)?;
    if !same_verified_output(&output.identity, receipt.output_identity()) {
        return Err(io::Error::other(
            "Converted output changed; staged original retained",
        ));
    }
    let output_pin = output.pin_read_only(cancel)?;
    let journal = LockedDirectory::open(journal_dir)?;
    let marker_path = write_marker(
        &journal,
        journal_dir,
        "staged",
        "staged-needs-review",
        &record_path,
        &staging_path,
        &staged.identity,
    )?;
    staged_pin.assert_unchanged(cancel)?;
    output_pin.assert_unchanged(cancel)?;
    let file = std::fs::File::open(&staging_path)?;
    write_marker(
        &journal,
        journal_dir,
        "handoff-attempt",
        "handoff-attempted-unknown",
        &record_path,
        &staging_path,
        &staged.identity,
    )?;
    backend.handoff(&file)?;
    staged_pin.assert_unchanged(cancel)?;
    output_pin.assert_unchanged(cancel)?;
    write_marker(
        &journal,
        journal_dir,
        "handoff-return",
        "handoff-returned-unverified",
        &record_path,
        &staging_path,
        &staged.identity,
    )?;
    // Keep staging record and source for an explicit later review. The mock
    // handoff does not grant permission to retry or remove the original.
    drop(thumbnail_guards);
    Ok(marker_path)
}

/// Both directories must be explicitly chosen by the trusted main process as
/// app-owned locations. They must already exist and must not be reparse points.
pub fn prepare(
    eligibility: Eligibility,
    receipt: &CommitReceipt,
    staging_dir: &Path,
    journal_dir: &Path,
    cancel: &AtomicBool,
) -> io::Result<PreparedRecycle> {
    if eligibility.action() != Action::Recycle
        || !eligibility.matches_receipt(receipt)
        || eligibility.approved_destination() != Some(staging_dir)
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Matching recycle eligibility required",
        ));
    }
    eligibility.revalidate(cancel)?;
    let staging = LockedDirectory::open(staging_dir)?;
    let journal = LockedDirectory::open(journal_dir)?;
    if staging.identity().0 != receipt.source_identity().device {
        return Err(io::Error::other(
            "Recycle staging must be on the source volume",
        ));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let staging_path = staging_dir.join(format!("{id}.original"));
    if staging_path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Recycle staging name exists",
        ));
    }
    let record_path = journal_dir.join(format!("recycle-{id}.json"));
    let record = RecycleIntent {
        version: 1,
        id: &id,
        phase: "pending-review",
        source: receipt.source_path(),
        output: &receipt.destination,
        staging: &staging_path,
        source_identity: receipt.source_identity(),
        output_identity: receipt.output_identity(),
        restore_location: "staging",
    };
    let bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
    if bytes.len() > 128 * 1024 {
        return Err(io::Error::other("Recycle review record is too large"));
    }
    let mut file = journal.create_new(&record_path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    eligibility.revalidate(cancel)?;
    Ok(PreparedRecycle {
        record_path,
        staging_path,
        _eligibility: eligibility,
        _staging: staging,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{
        original_eligibility::{self, Policy, ReviewApproval},
        output_commit::commit_png,
        output_transaction::StagedOutput,
        pixel_conversion::ConvertedStage,
        source_identity::SourceSnapshot,
    };
    use std::fs;
    struct MockHandoff {
        path: PathBuf,
        fail: bool,
    }
    #[test]
    fn permitting_delete_sharing_does_not_bind_a_shell_path_to_the_open_handle() {
        use std::{io::Read, os::windows::fs::OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        let root =
            std::env::temp_dir().join(format!("jxl-recycle-path-race-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let staged = root.join("staged.original");
        let displaced = root.join("displaced.original");
        fs::write(&staged, b"approved original").unwrap();
        let mut held = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&staged)
            .unwrap();
        fs::rename(&staged, &displaced).unwrap();
        fs::write(&staged, b"substituted file").unwrap();
        let mut held_bytes = Vec::new();
        held.read_to_end(&mut held_bytes).unwrap();
        assert_eq!(held_bytes, b"approved original");
        assert_eq!(fs::read(&staged).unwrap(), b"substituted file");
        drop(held);
        fs::remove_dir_all(root).unwrap();
    }
    impl HandleHandoff for MockHandoff {
        fn handoff(&self, file: &std::fs::File) -> io::Result<()> {
            use std::io::Read;
            let mut bytes = Vec::new();
            file.try_clone()?.read_to_end(&mut bytes)?;
            assert_eq!(bytes, b"original source bytes");
            assert!(fs::write(&self.path, b"replace").is_err());
            assert!(fs::rename(&self.path, self.path.with_extension("other")).is_err());
            if self.fail {
                Err(io::Error::other("simulated handoff failure"))
            } else {
                Ok(())
            }
        }
    }
    fn fixture() -> (PathBuf, CommitReceipt) {
        let root = std::env::temp_dir().join(format!("jxl-recycle-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("recycle-stage")).unwrap();
        fs::create_dir(root.join("recycle-journal")).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"original source bytes").unwrap();
        let cancel = AtomicBool::new(false);
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        stage.write_bounded(b"output", 32, &cancel).unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = commit_png(
            ConvertedStage::fixture(stage, verified, source.clone(), snapshot),
            &source,
            &root.join("output.jxl"),
            &cancel,
        )
        .unwrap();
        (root, receipt)
    }
    fn approved(receipt: &CommitReceipt, action: Action) -> Eligibility {
        let approval = if action == Action::Move {
            ReviewApproval::acknowledge_move(
                receipt,
                &receipt.source_path().parent().unwrap().join("moved.png"),
                true,
            )
            .unwrap()
        } else if action == Action::Recycle {
            ReviewApproval::acknowledge_recycle(
                receipt,
                &receipt
                    .source_path()
                    .parent()
                    .unwrap()
                    .join("recycle-stage"),
                true,
            )
            .unwrap()
        } else {
            ReviewApproval::acknowledge(receipt, action, true).unwrap()
        };
        original_eligibility::assess(
            Some(receipt),
            Policy {
                action,
                keep_if_not_smaller: false,
            },
            Some(approval),
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap()
    }
    #[test]
    fn durable_intent_is_review_only_and_keeps_both_files() {
        let (root, receipt) = fixture();
        let prepared = prepare(
            approved(&receipt, Action::Recycle),
            &receipt,
            &root.join("recycle-stage"),
            &root.join("recycle-journal"),
            &AtomicBool::new(false),
        )
        .unwrap();
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(&prepared.record_path).unwrap()).unwrap();
        assert_eq!(record["phase"], "pending-review");
        assert_eq!(record["restoreLocation"], "staging");
        assert!(!prepared.staging_path.exists());
        assert_eq!(
            fs::read(receipt.source_path()).unwrap(),
            b"original source bytes"
        );
        assert_eq!(fs::read(&receipt.destination).unwrap(), b"output");
        drop(prepared);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_other_action_and_mismatched_receipt_without_record() {
        let (root, receipt) = fixture();
        let (other, other_receipt) = fixture();
        assert!(prepare(
            approved(&receipt, Action::Move),
            &receipt,
            &root.join("recycle-stage"),
            &root.join("recycle-journal"),
            &AtomicBool::new(false)
        )
        .is_err());
        assert!(prepare(
            approved(&receipt, Action::Recycle),
            &other_receipt,
            &root.join("recycle-stage"),
            &root.join("recycle-journal"),
            &AtomicBool::new(false)
        )
        .is_err());
        assert!(prepare(
            approved(&receipt, Action::Recycle),
            &receipt,
            &root,
            &root.join("recycle-journal"),
            &AtomicBool::new(false)
        )
        .is_err());
        assert_eq!(
            fs::read_dir(root.join("recycle-journal")).unwrap().count(),
            0
        );
        assert_eq!(
            fs::read(receipt.source_path()).unwrap(),
            b"original source bytes"
        );
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(other).unwrap();
    }

    #[test]
    fn cancelled_intent_does_not_write_record_or_touch_source() {
        let (root, receipt) = fixture();
        let cancel = AtomicBool::new(true);
        assert!(prepare(
            approved(&receipt, Action::Recycle),
            &receipt,
            &root.join("recycle-stage"),
            &root.join("recycle-journal"),
            &cancel
        )
        .is_err());
        assert_eq!(
            fs::read_dir(root.join("recycle-journal")).unwrap().count(),
            0
        );
        assert_eq!(
            fs::read(receipt.source_path()).unwrap(),
            b"original source bytes"
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn handle_handoff_stages_only_approved_file_and_keeps_review_evidence() {
        tauri::async_runtime::block_on(async {
            for fail in [false, true] {
                let (root, receipt) = fixture();
                let catalog = crate::drop_intake::DropState::default();
                let intake = crate::drop_intake::build_result(
                    crate::catalog::discover(&[receipt.source_path().to_owned()], &[]),
                    &catalog,
                )
                .unwrap();
                let value = serde_json::to_value(intake).unwrap();
                let id = value["files"][0]["id"].as_str().unwrap();
                let prepared = prepare(
                    approved(&receipt, Action::Recycle),
                    &receipt,
                    &root.join("recycle-stage"),
                    &root.join("recycle-journal"),
                    &AtomicBool::new(false),
                )
                .unwrap();
                let stage = prepared.staging_path.clone();
                let intent = prepared.record_path.clone();
                let result = stage_and_handoff(
                    prepared,
                    &receipt,
                    &crate::batch_coordinator::BatchCoordinator::default(),
                    &catalog,
                    &crate::thumbnail_commands::ThumbnailState::default(),
                    id,
                    &root.join("recycle-journal"),
                    &MockHandoff {
                        path: stage.clone(),
                        fail,
                    },
                    &AtomicBool::new(false),
                )
                .await;
                assert_eq!(result.is_err(), fail);
                let review =
                    crate::recycle_review::enumerate(&root.join("recycle-journal")).unwrap();
                assert_eq!(review.len(), 1);
                assert_eq!(
                    review[0].disposition,
                    if fail {
                        "handoff-attempted-unknown"
                    } else {
                        "handoff-returned-unverified"
                    }
                );
                assert!(!receipt.source_path().exists());
                assert_eq!(fs::read(&stage).unwrap(), b"original source bytes");
                assert_eq!(fs::read(&receipt.destination).unwrap(), b"output");
                assert!(catalog.resolve_id(id).is_err());
                assert!(intent.exists());
                assert!(fs::read_dir(root.join("recycle-journal")).unwrap().count() >= 2);
                if let Ok(marker) = result {
                    let value: serde_json::Value =
                        serde_json::from_slice(&fs::read(marker).unwrap()).unwrap();
                    assert_eq!(value["phase"], "staged-needs-review");
                    assert_eq!(value["restoreLocation"], "staging");
                }
                fs::remove_dir_all(root).unwrap();
            }
        });
    }
}
