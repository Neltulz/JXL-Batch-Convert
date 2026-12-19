//! Private two-phase recycle protocol. No IPC and no automatic recovery.
//! The native helper seals an app-owned directory, but same-user processes and
//! pre-existing handles can still race pathname-based shell recycling. Records
//! are review-only and never authorize retries. Restore returns to staging.
use crate::{
    original_eligibility::Eligibility,
    original_move::Action,
    output_commit::{journal_io::LockedDirectory, CommitReceipt},
    process_runner::windows_job::Job,
};
use std::{
    ffi::OsString,
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

fn marker(
    journal: &LockedDirectory,
    directory: &Path,
    id: &str,
    phase: &str,
    stage: &Path,
    receipt: &CommitReceipt,
) -> io::Result<()> {
    let path = directory.join(format!("shell-recycle-{id}-{phase}.json"));
    let data = serde_json::to_vec(&serde_json::json!({"version":1,"phase":phase,"source":receipt.source_path(),"output":receipt.destination,"sourceIdentity":receipt.source_identity(),"outputIdentity":receipt.output_identity(),"staging":stage,"restoreLocation":"staging","outcome":"review-only"})).map_err(io::Error::other)?;
    let mut f = journal.create_new(&path)?;
    f.write_all(&data)?;
    f.sync_all()
}
struct Guard {
    child: Child,
    _job: Job,
    lines: mpsc::Receiver<io::Result<String>>,
}
fn authorize_handoff(
    record_attempt: impl FnOnce() -> io::Result<()>,
    input: &mut impl Write,
) -> io::Result<()> {
    record_attempt()?;
    input.write_all(b"R")
}
impl Drop for Guard {
    fn drop(&mut self) {
        // Before authorization, give the helper a chance to unseal the staging
        // directory for manual recovery. Only R can request shell recycling.
        if let Some(mut input) = self.child.stdin.take() {
            if input.write_all(b"C").is_ok() {
                drop(input);
                let deadline = Instant::now() + Duration::from_secs(3);
                while Instant::now() < deadline {
                    if matches!(self.child.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Guard {
    fn wait_line(
        &mut self,
        expected: &str,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> io::Result<()> {
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Recycle outcome requires review",
                ));
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Recycle outcome requires review",
                ));
            }
            match self.lines.recv_timeout(Duration::from_millis(50)) {
                Ok(Ok(line)) if line == expected => return Ok(()),
                Ok(_) => {
                    return Err(io::Error::other(
                        "Unexpected recycle helper response; review required",
                    ))
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other("Recycle helper exited; review required"))
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
}
fn start(helper: &Path, receipt: &CommitReceipt, stage: &Path) -> io::Result<Guard> {
    let mut args: Vec<OsString> = vec![
        "--stage-recycle".into(),
        receipt.source_path().as_os_str().into(),
    ];
    for identity in [receipt.source_identity()] {
        args.extend([
            identity.device.clone().into(),
            identity.inode.clone().into(),
            identity.size.to_string().into(),
            identity.sha256.clone().into(),
        ]);
    }
    args.push(receipt.destination.as_os_str().into());
    let identity = receipt.output_identity();
    args.extend([
        identity.device.clone().into(),
        identity.inode.clone().into(),
        identity.size.to_string().into(),
        identity.sha256.clone().into(),
    ]);
    args.push(stage.as_os_str().into());
    let job = Job::new()?;
    let mut child = Command::new(helper)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000 | 0x0000_0004)
        .spawn()?;
    receipt.mutation_possible.store(true, std::sync::atomic::Ordering::Release);
    if let Err(e) = job.assign_and_resume(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("Missing recycle helper output"))?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match reader.by_ref().take(128).read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if tx
                        .send(Ok(line.trim_end_matches(['\r', '\n']).to_owned()))
                        .is_err()
                    {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    break;
                }
            }
        }
    });
    Ok(Guard {
        child,
        _job: job,
        lines: rx,
    })
}
/// Private only: caller must hold shared batch/catalog exclusion and quiesce all
/// readers through return. Never invoke from recovery or as an implicit retry.
/// A real shell failure or process interruption after spawn is always uncertain.
fn recycle_inner(
    eligibility: Eligibility,
    receipt: &CommitReceipt,
    approved_parent: &Path,
    journal_dir: &Path,
    helper: &Path,
    cancel: &AtomicBool,
    before_spawn: impl FnOnce(),
) -> io::Result<PathBuf> {
    if eligibility.action() != Action::Recycle
        || !eligibility.matches_receipt(receipt)
        || eligibility.approved_destination() != Some(approved_parent)
        || !helper.is_absolute()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Recycle approval does not match",
        ));
    }
    eligibility.revalidate(cancel)?;
    let parent = LockedDirectory::open(approved_parent)?;
    if parent.identity().0 != receipt.source_identity().device {
        return Err(io::Error::other("Recycle staging must be on source volume"));
    }
    let journal = LockedDirectory::open(journal_dir)?;
    let id = uuid::Uuid::new_v4().to_string();
    let name = receipt
        .source_path()
        .file_name()
        .ok_or_else(|| io::Error::other("Invalid source name"))?;
    let stage = approved_parent
        .join(format!(".jxl-recycle-{id}"))
        .join(name);
    marker(&journal, journal_dir, &id, "intent", &stage, receipt)?;
    eligibility.revalidate(cancel)?;
    drop(eligibility);
    before_spawn();
    let mut guard = start(helper, receipt, &stage)?;
    let deadline = Instant::now() + Duration::from_secs(120);
    guard.wait_line("STAGED", deadline, cancel)?;
    marker(
        &journal,
        journal_dir,
        &id,
        "staged-unknown",
        &stage,
        receipt,
    )?;
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Staged original requires review",
        ));
    }
    let input = guard
        .child
        .stdin
        .as_mut()
        .ok_or_else(|| io::Error::other("Recycle helper input unavailable"))?;
    authorize_handoff(
        || {
            marker(
                &journal,
                journal_dir,
                &id,
                "handoff-attempted-unknown",
                &stage,
                receipt,
            )?;
            if cancel.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Cancelled before recycle handoff",
                ));
            }
            Ok(())
        },
        input,
    )?;
    drop(guard.child.stdin.take());
    guard.wait_line("RECYCLED", deadline, cancel)?;
    marker(
        &journal,
        journal_dir,
        &id,
        "shell-returned-unverified",
        &stage,
        receipt,
    )?;
    loop {
        if let Some(status) = guard.child.try_wait()? {
            if !status.success() {
                return Err(io::Error::other(
                    "Recycle returned but staging permission recovery failed; review required",
                ));
            }
            break;
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Recycle returned but staging permission recovery is uncertain",
            ));
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(stage)
}

/// Coordinates with batch work and all registered source readers. Once helper
/// launch is attempted, invalidate the old catalog path even on errors or unwind.
pub async fn recycle_coordinated(
    eligibility: Eligibility,
    receipt: &CommitReceipt,
    approved_parent: &Path,
    journal_dir: &Path,
    helper: &Path,
    cancel: &AtomicBool,
    coordinator: &crate::batch_coordinator::BatchCoordinator,
    catalog: &crate::drop_intake::DropState,
    thumbnails: &crate::thumbnail_commands::ThumbnailState,
    file_id: &str,
    notice: &mpsc::Sender<crate::original_move_coordinator::MoveNotice>,
) -> io::Result<PathBuf> {
    let _batch = coordinator.lock_for_original_action()?;
    if !eligibility.matches_receipt(receipt) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Mismatched receipt",
        ));
    }
    let aliases = catalog
        .discover_catalog_aliases(file_id, receipt.source_identity(), cancel)
        .map_err(io::Error::other)?;
    let mut guards = Vec::new();
    for id in &aliases {
        guards.push(thumbnails.quiesce(id).await.map_err(io::Error::other)?);
    }
    let lease = catalog
        .begin_catalog_mutation(file_id, receipt.source_identity(), cancel)
        .map_err(io::Error::other)?;
    if lease.aliases() != aliases {
        return Err(io::Error::other("Catalog aliases changed"));
    }
    let attempted = std::cell::Cell::new(false);
    let result = recycle_inner(
        eligibility,
        receipt,
        approved_parent,
        journal_dir,
        helper,
        cancel,
        || {
            lease.mark_source_action_attempt();
            attempted.set(true);
        },
    );
    if attempted.get() {
        let invalidated = lease.invalidate_uncertain();
        for alias in aliases {
            let _ = notice
                .send(crate::original_move_coordinator::MoveNotice::Invalidated { file_id: alias });
        }
        invalidated.map_err(io::Error::other)?;
    }
    drop(guards);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handoff_requires_durable_attempt_before_authorization() {
        let mut shell = Vec::new();
        assert!(authorize_handoff(
            || Err(io::Error::other("simulated journal failure")),
            &mut shell
        )
        .is_err());
        assert!(shell.is_empty());
        let mut recorded = false;
        authorize_handoff(
            || {
                recorded = true;
                Ok(())
            },
            &mut shell,
        )
        .unwrap();
        assert!(recorded);
        assert_eq!(shell, b"R");
    }
    #[test]
    fn native_stage_without_authorization_preserves_recoverable_original() {
        use crate::{
            output_transaction::StagedOutput, pixel_conversion::ConvertedStage,
            source_identity::SourceSnapshot,
        };
        use std::fs;
        let helper = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/remove-original.exe");
        if !helper.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-recycle-abort-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"original").unwrap();
        let cancel = AtomicBool::new(false);
        let staged = StagedOutput::create(&root, &root.join("journal")).unwrap();
        staged.write_bounded(b"output", 32, &cancel).unwrap();
        let verified = staged.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = crate::output_commit::commit_png(
            ConvertedStage::fixture(staged, verified, source.clone(), snapshot),
            &source,
            &root.join("output.jxl"),
            &cancel,
        )
        .unwrap();
        let destination = root
            .join(format!(".jxl-recycle-{}", uuid::Uuid::new_v4()))
            .join("source.png");
        let mut guard = start(&helper, &receipt, &destination).unwrap();
        guard
            .wait_line("STAGED", Instant::now() + Duration::from_secs(10), &cancel)
            .unwrap();
        drop(guard);
        assert_eq!(fs::read(&destination).unwrap(), b"original");
        fs::rename(&destination, &source).unwrap();
        assert_eq!(fs::read(&receipt.destination).unwrap(), b"output");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_spawn_invalidates_catalog_and_keeps_original_for_review() {
        use crate::{
            original_eligibility::{self, Policy, ReviewApproval},
            output_commit::commit_png,
            output_transaction::StagedOutput,
            pixel_conversion::ConvertedStage,
            source_identity::SourceSnapshot,
        };
        use std::fs;
        tauri::async_runtime::block_on(async {
            let root = std::env::temp_dir()
                .join(format!("jxl-recycle-coordinator-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let source = root.join("source.png");
            fs::write(&source, b"original").unwrap();
            let cancel = AtomicBool::new(false);
            let staged = StagedOutput::create(&root, &root.join("output-journal")).unwrap();
            staged.write_bounded(b"output", 32, &cancel).unwrap();
            let verified = staged.capture_after_encoding(&cancel).unwrap();
            let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
            let receipt = commit_png(
                ConvertedStage::fixture(staged, verified, source.clone(), snapshot),
                &source,
                &root.join("output.jxl"),
                &cancel,
            )
            .unwrap();
            let journal = root.join("recycle-journal");
            fs::create_dir(&journal).unwrap();
            let approval = ReviewApproval::acknowledge_recycle(&receipt, &root, true).unwrap();
            let eligibility = original_eligibility::assess(
                Some(&receipt),
                Policy {
                    action: Action::Recycle,
                    keep_if_not_smaller: false,
                },
                Some(approval),
                &cancel,
            )
            .unwrap()
            .unwrap();
            let catalog = crate::drop_intake::DropState::default();
            let intake = crate::drop_intake::build_result(
                crate::catalog::discover(&[source.clone()], &[]),
                &catalog,
            )
            .unwrap();
            let json = serde_json::to_value(intake).unwrap();
            let id = json["files"][0]["id"].as_str().unwrap();
            let (notice, events) = mpsc::channel();
            let result = recycle_coordinated(
                eligibility,
                &receipt,
                &root,
                &journal,
                &root.join("missing-helper.exe"),
                &cancel,
                &crate::batch_coordinator::BatchCoordinator::default(),
                &catalog,
                &crate::thumbnail_commands::ThumbnailState::default(),
                id,
                &notice,
            )
            .await;
            assert!(result.is_err());
            assert!(catalog.resolve_id(id).is_err());
            assert!(
                matches!(events.try_recv(), Ok(crate::original_move_coordinator::MoveNotice::Invalidated { file_id }) if file_id == id)
            );
            assert_eq!(fs::read(&source).unwrap(), b"original");
            assert_eq!(
                crate::recycle_native_review::enumerate(&journal).unwrap()[0].disposition,
                "interrupted-needs-review"
            );
            fs::remove_dir_all(root).unwrap();
        });
    }
}
