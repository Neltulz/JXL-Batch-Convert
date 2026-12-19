//! Deferred original actions using verified conversion receipts.
//! Run in the coordinator's exclusive post-conversion phase.
//! Other formats and any uncertainty remain in place for review. No IPC.
use crate::{
    original_protection_evidence::AutomaticReceipt,
    original_eligibility,
    original_move_coordinator::{MoveNotice, MoveRuntime},
};
use std::{
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::{atomic::AtomicBool, mpsc::Sender},
};

pub struct DeferredOriginalAction {
    pub delete: bool,
    pub file_id: String,
    pub receipt: AutomaticReceipt,
    pub destination: PathBuf,
    pub enabled: bool,
    pub keep_if_not_smaller: bool,
}
/// Captured from the validated settings that are also persisted in the batch
/// checkpoint. Unsupported protected-original actions fail explicitly.
#[derive(Clone, Debug)]
pub struct AutomaticMovePolicy {
    pub move_verified_originals: bool,
    pub delete_verified_originals: bool,
    pub recycle_verified_originals: bool,
    protected_folder: Option<String>,
    subfolder: String,
    prefix: String,
    suffix: String,
    pub keep_if_not_smaller: bool,
}
impl AutomaticMovePolicy {
    pub fn from_settings(settings: &crate::settings::Settings) -> io::Result<Self> {
        Self::parse(settings, false)
    }
    pub(crate) fn from_settings_allow_archive(
        settings: &crate::settings::Settings,
    ) -> io::Result<Self> {
        Self::parse(settings, true)
    }
    fn parse(settings: &crate::settings::Settings, allow_archive: bool) -> io::Result<Self> {
        let v = serde_json::to_value(settings).map_err(io::Error::other)?;
        let archive = allow_archive && v["protectedOriginalAction"] == "archive";
        if !(v["originalAction"] == "move"
            || v["originalAction"] == "delete"
            || v["originalAction"] == "recycle"
            || ((archive || v["protectedOriginalAction"] == "move")
                && v["originalAction"] == "keep"))
            || v["protectOriginals"] != true
            || !(v["protectedOriginalAction"] == "keep"
                || v["protectedOriginalAction"] == "move"
                || (allow_archive && v["protectedOriginalAction"] == "archive"))
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Enable original protection before choosing automatic original actions.",
            ));
        }
        if v["protectedOriginalAction"] == "archive" {
            crate::original_archive_coordinator::ArchivePolicy::from_settings(settings)?;
        }
        let string = |key: &str| {
            v[key]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| io::Error::other("Invalid original move policy"))
        };
        Ok(Self {
            move_verified_originals: v["originalAction"] == "move",
            delete_verified_originals: v["originalAction"] == "delete",
            recycle_verified_originals: v["originalAction"] == "recycle",
            protected_folder: if v["protectedOriginalAction"] == "move" {
                match v["protectedOriginalDestination"].as_str() {
                    Some("configured") => Some(string("originalSubfolder")?),
                    Some("custom") => Some(string("protectedCustomSubfolder")?),
                    Some("input") => None,
                    _ => return Err(io::Error::other("Invalid protected destination")),
                }
            } else {
                None
            },
            subfolder: string("originalSubfolder")?,
            prefix: string("originalPrefix")?,
            suffix: string("originalSuffix")?,
            keep_if_not_smaller: v["keepOriginalIfNotSmaller"]
                .as_bool()
                .ok_or_else(|| io::Error::other("Invalid size policy"))?,
        })
    }
    pub fn destination(&self, source: &Path) -> io::Result<PathBuf> {
        self.named_destination(source, &self.subfolder)
    }
    pub fn moves_protected(&self) -> bool {
        self.protected_folder.is_some()
    }
    pub fn protected_destination(&self, source: &Path) -> io::Result<PathBuf> {
        let folder = self
            .protected_folder
            .as_ref()
            .ok_or_else(|| io::Error::other("Protected move disabled"))?;
        self.named_destination(source, folder)
    }
    fn named_destination(&self, source: &Path, folder: &str) -> io::Result<PathBuf> {
        let parent = source
            .parent()
            .ok_or_else(|| io::Error::other("Source folder unavailable"))?;
        let stem = source
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| io::Error::other("Invalid source name"))?;
        let extension = source
            .extension()
            .and_then(|s| s.to_str())
            .ok_or_else(|| io::Error::other("Source extension unavailable"))?;
        Ok(parent
            .join(folder)
            .join(format!("{}{stem}{}.{extension}", self.prefix, self.suffix)))
    }
}

/// Create only the configured direct child of the source directory. Holding
/// both directory handles excludes replacement while the action is prepared.
pub(crate) fn prepare_subfolder(
    source: &Path,
    destination: &Path,
) -> io::Result<(
    crate::output_commit::journal_io::LockedDirectory,
    crate::output_commit::journal_io::LockedDirectory,
)> {
    use crate::output_commit::journal_io::LockedDirectory;
    let source_parent = source
        .parent()
        .ok_or_else(|| io::Error::other("Source parent unavailable"))?;
    let target_parent = destination
        .parent()
        .ok_or_else(|| io::Error::other("Originals folder unavailable"))?;
    if target_parent.parent() != Some(source_parent) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Originals folder must be a direct child of the input folder",
        ));
    }
    let name = target_parent
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::other("Invalid originals folder"))?;
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.encode_utf16().count() > 255
        || name
            .chars()
            .any(|c| c <= '\u{1f}' || "<>:\"/\\|?*".contains(c))
        || !matches!(
            Path::new(name).components().next(),
            Some(Component::Normal(_))
        )
    {
        return Err(io::Error::other("Invalid originals folder"));
    }
    let parent = LockedDirectory::open(source_parent)?;
    match std::fs::create_dir(target_parent) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e),
    }
    let child = LockedDirectory::open(target_parent)?;
    if parent.identity().0 != child.identity().0 {
        return Err(io::Error::other(
            "Originals folder must remain on source volume",
        ));
    }
    Ok((parent, child))
}

fn record(
    journal: &crate::output_commit::journal_io::LockedDirectory,
    root: &Path,
    id: &str,
    phase: &str,
    item: &DeferredOriginalAction,
) -> io::Result<()> {
    let receipt = item.receipt.commit();
    let policy = if item.receipt.is_raster() {
        if item.delete { "verified-raster-delete" } else { "verified-raster-move" }
    } else if item.receipt.is_png() {
        if item.delete { "verified-png-delete" } else { "verified-png-move" }
    } else if item.delete {
        "verified-jpeg-delete"
    } else {
        "verified-jpeg-move"
    };
    let value = serde_json::json!({"version":1,"id":id,"phase":phase,"fileId":item.file_id,"source":receipt.source_path(),"output":receipt.destination,"destination":item.destination,"sourceIdentity":receipt.source_identity(),"outputIdentity":receipt.output_identity(),"keepIfNotSmaller":item.keep_if_not_smaller,"policy":policy,"recovery":"review-only"});
    let bytes = serde_json::to_vec(&value).map_err(io::Error::other)?;
    if bytes.len() > 65536 {
        return Err(io::Error::other("Deferred move record exceeds limit"));
    }
    let mut file = journal.create_new(&root.join(format!("deferred-move-{id}-{phase}.json")))?;
    file.write_all(&bytes)?;
    file.sync_all()
}

/// Runs on the active batch worker after conversions complete. The coordinator
/// retains exclusive ownership until the caller emits the final batch event.
/// Unrelated formats never enter this typed queue.
pub fn run_post_conversion(
    coordinator: &crate::batch_coordinator::BatchCoordinator,
    runtime: &MoveRuntime,
    journal_root: &Path,
    jobs: Vec<DeferredOriginalAction>,
    cancel: &AtomicBool,
    notice: &Sender<MoveNotice>,
    mut report: impl FnMut(&str, Outcome),
) -> io::Result<()> {
    if !runtime.uses_coordinator(coordinator) || jobs.len() > 10000 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid automatic move phase",
        ));
    }
    let journal = crate::output_commit::journal_io::LockedDirectory::open(journal_root)?;
    coordinator.enter_post_conversion()?;
    for job in jobs {
        let file_id = job.file_id.clone();
        let id = uuid::Uuid::new_v4().to_string();
        let intent = if job.delete { crate::original_action_retry::RetryIntent::Delete } else {
            crate::original_action_retry::RetryIntent::Move { destination: job.destination.clone(), prepare_subfolder: true }
        };
        if let Err(error) = record(&journal, journal_root, &id, "pending", &job).and_then(|_| {
            crate::original_retry_store::plan(&file_id, job.receipt.commit(), Some(job.receipt.verification()), &intent, job.keep_if_not_smaller)
        }) {
            if !cancel.load(std::sync::atomic::Ordering::Acquire) {
                job.retain_for_retry(coordinator)?;
            }
            report(
                &file_id,
                Outcome::Review(format!("Could not record pending action: {error}")),
            );
            continue;
        }
        let receipt = job.receipt.commit();
        let outcome = if cancel.load(std::sync::atomic::Ordering::Acquire) {
            Outcome::Review("Cancelled; pending action requires review".into())
        } else if !job.enabled
            || (job.keep_if_not_smaller
                && receipt.output_identity().size >= receipt.source_identity().size)
        {
            Outcome::Kept
        } else if job.delete {
            tauri::async_runtime::block_on(job.run(runtime, cancel, notice))
        } else {
            match prepare_subfolder(receipt.source_path(), &job.destination) {
                Err(e) => Outcome::Review(e.to_string()),
                Ok(_guards) => tauri::async_runtime::block_on(job.run(runtime, cancel, notice)),
            }
        };
        if !matches!(&outcome, Outcome::Review(_)) {
            // A failed completion sync leaves the plan visible for manual review.
            let _ = crate::original_retry_store::close_plan(receipt);
        }
        let retry = matches!(&outcome, Outcome::Review(_)) && !cancel.load(std::sync::atomic::Ordering::Acquire);
        let phase = match &outcome {
            Outcome::Moved => "moved",
            Outcome::Deleted => "deleted",
            Outcome::Kept => "kept",
            Outcome::Review(_) => "review",
        };
        let status = (|| -> io::Result<()> {
            let mut f = journal
                .create_new(&journal_root.join(format!("deferred-move-{id}-{phase}.json")))?;
            f.write_all(serde_json::to_vec(&serde_json::json!({"version":1,"id":id,"phase":phase,"recovery":"review-only"})).map_err(io::Error::other)?.as_slice())?;
            f.sync_all()
        })();
        if retry { job.retain_for_retry(coordinator)?; }
        if let Err(error) = status {
            report(
                &file_id,
                Outcome::Review(format!(
                    "Action status could not be saved; inspect pending records: {error}"
                )),
            );
        } else {
            report(&file_id, outcome);
        }
    }
    Ok(())
}

/// Private blocking supervisor. Pending records are review-only after restart;
/// they never recreate an action capability or trigger an automatic retry.
pub fn supervise_after_drain(
    coordinator: &crate::batch_coordinator::BatchCoordinator,
    batch_id: u64,
    runtime: &MoveRuntime,
    journal_root: &Path,
    jobs: Vec<DeferredOriginalAction>,
    cancel: &AtomicBool,
    notice: &Sender<MoveNotice>,
) -> io::Result<Vec<Outcome>> {
    if !runtime.uses_coordinator(coordinator) || jobs.len() > 10000 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid deferred move supervisor",
        ));
    }
    let journal = crate::output_commit::journal_io::LockedDirectory::open(journal_root)?;
    let mut pending = Vec::with_capacity(jobs.len());
    for job in jobs {
        let id = uuid::Uuid::new_v4().to_string();
        record(&journal, journal_root, &id, "pending", &job)?;
        pending.push((id, job));
    }
    coordinator.drain(batch_id)?;
    let mut results = Vec::with_capacity(pending.len());
    for (id, job) in pending {
        let receipt = job.receipt.commit();
        let outcome = if cancel.load(std::sync::atomic::Ordering::Acquire) {
            Outcome::Review("Cancelled; pending action requires review".into())
        } else if !job.enabled
            || (job.keep_if_not_smaller
                && receipt.output_identity().size >= receipt.source_identity().size)
        {
            Outcome::Kept
        } else if job.delete {
            tauri::async_runtime::block_on(job.run(runtime, cancel, notice))
        } else {
            match prepare_subfolder(receipt.source_path(), &job.destination) {
                Err(e) => Outcome::Review(e.to_string()),
                Ok(_guards) => tauri::async_runtime::block_on(job.run(runtime, cancel, notice)),
            }
        };
        // Move execution has its own durable intent/completion records. If this
        // summary write fails, pending is intentionally retained for review.
        let phase = match &outcome {
            Outcome::Moved => "moved",
            Outcome::Deleted => "deleted",
            Outcome::Kept => "kept",
            Outcome::Review(_) => "review",
        };
        // `job` is consumed by execution; record only bounded status separately.
        let mut f =
            journal.create_new(&journal_root.join(format!("deferred-move-{id}-{phase}.json")))?;
        f.write_all(
            serde_json::to_vec(
                &serde_json::json!({"version":1,"id":id,"phase":phase,"recovery":"review-only"}),
            )
            .map_err(io::Error::other)?
            .as_slice(),
        )?;
        f.sync_all()?;
        results.push(outcome);
    }
    Ok(results)
}
#[derive(Debug)]
pub enum Outcome {
    Moved,
    Deleted,
    Kept,
    Review(String),
}
impl DeferredOriginalAction {
    fn retain_for_retry(self, coordinator: &crate::batch_coordinator::BatchCoordinator) -> io::Result<()> {
        use crate::original_action_retry::{RetryIntent, RetryReceipt};
        let intent = if self.delete { RetryIntent::Delete } else { RetryIntent::Move { destination: self.destination, prepare_subfolder: true } };
        coordinator.review_receipts().insert_retry(self.file_id, RetryReceipt::Verified(self.receipt), intent, self.keep_if_not_smaller)
    }
    pub async fn run(
        &self,
        runtime: &MoveRuntime,
        cancel: &AtomicBool,
        notice: &Sender<MoveNotice>,
    ) -> Outcome {
        let receipt = self.receipt.commit();
        let assess = if self.delete {
            original_eligibility::assess_automatic_verified_delete
        } else {
            original_eligibility::assess_automatic_verified
        };
        let eligibility = match assess(
            &self.receipt,
            &self.destination,
            self.enabled,
            self.keep_if_not_smaller,
            cancel,
        ) {
            Ok(Some(v)) => v,
            Ok(None) => return Outcome::Kept,
            Err(error) => return Outcome::Review(error.to_string()),
        };
        if self.delete {
            return match runtime
                .delete_original(&self.file_id, receipt, eligibility, cancel, notice)
                .await
            {
                Ok(_) => Outcome::Deleted,
                Err(error) => Outcome::Review(error.to_string()),
            };
        }
        match self.destination.try_exists() {
            Ok(true) => return Outcome::Review("Original destination already exists; no file was overwritten. Resolve the collision, then retry this action.".into()),
            Err(error) => return Outcome::Review(error.to_string()),
            Ok(false) => (),
        }
        match runtime
            .move_original(
                &self.file_id,
                receipt,
                eligibility,
                &self.destination,
                cancel,
                notice,
            )
            .await
        {
            Ok(_) => Outcome::Moved,
            Err(error) => Outcome::Review(error.to_string()),
        }
    }
}
/// Bounded, read-only recovery. Records are untrusted and never resume actions.
pub fn review_deferred(journal_root: &Path) -> io::Result<Vec<(String, &'static str)>> {
    use std::{
        collections::{BTreeMap, BTreeSet},
        io::Read,
    };
    let dir = crate::output_commit::journal_io::LockedDirectory::open(journal_root)?;
    let mut entries: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (index, entry) in std::fs::read_dir(journal_root)?.enumerate() {
        if index >= 100000 {
            return Err(io::Error::other("Deferred review inventory exceeds limit"));
        }
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(tail) = name.strip_prefix("deferred-move-") else {
            continue;
        };
        if tail.len() < 38 || !tail.is_char_boundary(36) {
            entries
                .entry(name.to_owned())
                .or_default()
                .insert("invalid".into());
            continue;
        }
        let (id, rest) = tail.split_at(36);
        let phase = rest.strip_prefix('-').and_then(|s| s.strip_suffix(".json"));
        if !uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id)
            || !matches!(
                phase,
                Some("pending" | "moved" | "deleted" | "kept" | "review")
            )
        {
            entries
                .entry(name.to_owned())
                .or_default()
                .insert("invalid".into());
            continue;
        }
        let mut bytes = Vec::new();
        let valid = dir
            .read_locked(&entry.path())
            .and_then(|f| f.take(65537).read_to_end(&mut bytes))
            .is_ok()
            && bytes.len() <= 65536
            && serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .is_some_and(|v| valid_deferred_record(&v, id, phase.unwrap()));
        entries.entry(id.to_owned()).or_default().insert(if valid {
            phase.unwrap().to_owned()
        } else {
            "invalid".into()
        });
    }
    Ok(entries
        .into_iter()
        .map(|(id, phases)| {
            let results = phases
                .iter()
                .filter(|p| matches!(p.as_str(), "moved" | "deleted" | "kept" | "review"))
                .count();
            let status = if phases.contains("invalid") || !phases.contains("pending") || results > 1
            {
                "invalid-needs-review"
            } else if phases.contains("moved") {
                "moved-needs-review"
            } else if phases.contains("deleted") {
                "deleted-needs-review"
            } else if phases.contains("kept") {
                "kept-needs-review"
            } else {
                "pending-needs-review"
            };
            (id, status)
        })
        .collect())
}

fn valid_deferred_record(v: &serde_json::Value, id: &str, phase: &str) -> bool {
    let Some(object) = v.as_object() else {
        return false;
    };
    if v["version"] != 1 || v["id"] != id || v["phase"] != phase || v["recovery"] != "review-only" {
        return false;
    }
    if phase != "pending" {
        return object.len() == 4;
    }
    if object.len() != 12
        || !matches!(
            v["policy"].as_str(),
            Some("verified-jpeg-move" | "verified-jpeg-delete" | "verified-png-move" | "verified-png-delete"
                | "verified-raster-move" | "verified-raster-delete")
        )
        || !v["keepIfNotSmaller"].is_boolean()
        || !v["fileId"]
            .as_str()
            .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok_and(|u| u.to_string() == s))
    {
        return false;
    }
    for key in ["source", "output", "destination"] {
        let Some(s) = v[key].as_str() else {
            return false;
        };
        let path = Path::new(s);
        if !path.is_absolute()
            || path
                .components()
                .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
        {
            return false;
        }
    }
    if v["source"] == v["output"]
        || v["source"] == v["destination"]
        || v["output"] == v["destination"]
    {
        return false;
    }
    for key in ["sourceIdentity", "outputIdentity"] {
        let Ok(identity) =
            serde_json::from_value::<crate::source_identity::SourceIdentity>(v[key].clone())
        else {
            return false;
        };
        if identity.device.is_empty()
            || identity.device == "0"
            || identity.inode.is_empty()
            || identity.inode == "0"
            || identity.sha256.len() != 64
            || !identity.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return false;
        }
    }
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_post_conversion_remains_review_only_after_restart() {
        use crate::{
            output_commit::commit_png, output_transaction::StagedOutput,
            pixel_conversion::ConvertedStage, source_identity::SourceSnapshot,
        };
        use std::sync::Arc;
        let root = std::env::temp_dir().join(format!("jxl-auto-cancel-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.jpg");
        std::fs::write(&source, b"original fixture").unwrap();
        let cancel = AtomicBool::new(false);
        let journal = root.join("journal");
        let stage = StagedOutput::create(&root, &journal).unwrap();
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
        let coordinator = Arc::new(crate::batch_coordinator::BatchCoordinator::default());
        let runtime = MoveRuntime::from_parts(
            coordinator.clone(),
            Arc::new(crate::drop_intake::DropState::default()),
            crate::thumbnail_commands::ThumbnailState::default(),
            journal.clone(),
        );
        let worker = coordinator.clone();
        let worker_journal = journal.clone();
        let destination = root.join("_JXLBC_Originals/source.jpg");
        let job = DeferredOriginalAction {
            delete: false,
            file_id: uuid::Uuid::new_v4().to_string(),
            receipt: crate::jpeg_batch::JpegReceipt::fixture(receipt).into(),
            destination,
            enabled: true,
            keep_if_not_smaller: false,
        };
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let batch = coordinator
            .start_action_for_test(move || {
                let (tx, _rx) = std::sync::mpsc::channel();
                run_post_conversion(
                    &worker,
                    &runtime,
                    &worker_journal,
                    vec![job],
                    &AtomicBool::new(true),
                    &tx,
                    |_, result| {
                        result_tx.send(result).unwrap();
                    },
                )
            })
            .unwrap();
        coordinator.drain(batch).unwrap();
        assert!(matches!(result_rx.recv().unwrap(), Outcome::Review(_)));
        assert!(coordinator.review_receipts().retry_entries().unwrap().is_empty());
        assert_eq!(std::fs::read(&source).unwrap(), b"original fixture");
        assert_eq!(
            review_deferred(&journal).unwrap()[0].1,
            "pending-needs-review"
        );
        // Re-reading a new inventory never resumes the pending action.
        assert_eq!(
            review_deferred(&journal).unwrap()[0].1,
            "pending-needs-review"
        );
        assert!(source.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn policy_requires_explicit_supported_settings_and_uses_configured_names() {
        let mut v = serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap();
        assert!(AutomaticMovePolicy::from_settings(
            &crate::settings::Settings::parse(v.clone()).unwrap()
        )
        .is_err());
        v["originalAction"] = "move".into();
        v["protectedOriginalAction"] = "keep".into();
        v["originalPrefix"] = "pre-".into();
        v["originalSuffix"] = " [source]".into();
        let policy =
            AutomaticMovePolicy::from_settings(&crate::settings::Settings::parse(v).unwrap())
                .unwrap();
        let source = std::env::temp_dir().join("input.jpg");
        assert_eq!(
            policy.destination(&source).unwrap(),
            source
                .parent()
                .unwrap()
                .join("_JXLBC_Originals")
                .join("pre-input [source].jpg")
        );
        assert!(policy.keep_if_not_smaller);
    }
    #[test]
    fn subfolder_preparation_refuses_unrelated_paths_and_existing_files() {
        let root = std::env::temp_dir().join(format!("jxl-auto-folder-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.jpg");
        std::fs::write(&source, b"original").unwrap();
        assert!(prepare_subfolder(
            &source,
            &root.join("other").join("nested").join("moved.jpg")
        )
        .is_err());
        let folder = root.join("blocked");
        std::fs::write(&folder, b"do not replace").unwrap();
        assert!(prepare_subfolder(&source, &folder.join("moved.jpg")).is_err());
        assert_eq!(std::fs::read(&folder).unwrap(), b"do not replace");
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn recovery_marks_forged_or_incomplete_records_for_review() {
        let root = std::env::temp_dir().join(format!("jxl-auto-review-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let forged =
            serde_json::json!({"version":1,"id":id,"phase":"pending","recovery":"review-only"});
        std::fs::write(
            root.join(format!("deferred-move-{id}-pending.json")),
            serde_json::to_vec(&forged).unwrap(),
        )
        .unwrap();
        assert_eq!(review_deferred(&root).unwrap()[0].1, "invalid-needs-review");
        std::fs::remove_dir_all(root).unwrap();
    }
}
