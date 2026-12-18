//! Private protected-original archive action. The original is always retained.
//! Same-user pathname substitution remains possible during initial 7z creation;
//! durable archive records are review-only. No IPC or automatic recovery.
use crate::{
    archive_create::{self, Compression},
    archive_publish,
    batch_coordinator::BatchCoordinator,
    drop_intake::DropState,
    output_commit::ArchiveEvidence,
    source_identity::{same_verified_output, SourceSnapshot},
};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};
fn archive_record(
    journal: &crate::output_commit::journal_io::LockedDirectory,
    root: &Path,
    id: &str,
    phase: &str,
    receipt: &ArchiveEvidence,
    destination: &Path,
) -> io::Result<()> {
    let value = serde_json::json!({"version":1,"id":id,"phase":phase,"source":receipt.source_path(),"output":receipt.destination(),"destination":destination,"sourceIdentity":receipt.source_identity(),"outputIdentity":receipt.output_identity(),"recovery":"review-only","original":"retained"});
    let bytes = serde_json::to_vec(&value).map_err(io::Error::other)?;
    if bytes.len() > 65536 {
        return Err(io::Error::other("Archive action record too large"));
    }
    let mut file =
        journal.create_new(&root.join(format!("protected-archive-{id}-{phase}.json")))?;
    file.write_all(&bytes)?;
    file.sync_all()
}
pub struct ArchivePolicy {
    destination_mode: String,
    folder: String,
    compression: Compression,
    threads: u8,
    keep_if_not_smaller: bool,
    reserves: crate::resource_monitor::ResourceReserves,
    include_preview: bool,
}
impl ArchivePolicy {
    pub fn from_settings(settings: &crate::settings::Settings) -> io::Result<Self> {
        let v = serde_json::to_value(settings).map_err(io::Error::other)?;
        if v["protectOriginals"] != true || v["protectedOriginalAction"] != "archive" {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Archive policy or embedded preview is unsupported",
            ));
        }
        let mode = v["protectedOriginalDestination"]
            .as_str()
            .ok_or_else(|| io::Error::other("Invalid destination"))?
            .to_owned();
        let folder = match mode.as_str() {
            "configured" => v["originalSubfolder"].as_str(),
            "custom" => v["protectedCustomSubfolder"].as_str(),
            "input" => Some(""),
            _ => None,
        }
        .ok_or_else(|| io::Error::other("Invalid archive folder"))?
        .to_owned();
        let compression = match v["archivePreset"].as_str() {
            Some("store") => Compression::Store,
            Some("fastest") => Compression::Fastest,
            Some("fast") => Compression::Fast,
            Some("normal") => Compression::Normal,
            Some("maximum") => Compression::Maximum,
            Some("ultra") => Compression::Ultra,
            _ => return Err(io::Error::other("Invalid archive preset")),
        };
        Ok(Self {
            destination_mode: mode,
            folder,
            compression,
            threads: v["archiveThreads"]
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| (1..=16).contains(n))
                .ok_or_else(|| io::Error::other("Invalid archive threads"))?,
            keep_if_not_smaller: v["keepOriginalIfNotSmaller"]
                .as_bool()
                .ok_or_else(|| io::Error::other("Invalid size policy"))?,
            include_preview: v["archiveThumbnail"]
                .as_bool()
                .ok_or_else(|| io::Error::other("Invalid preview option"))?,
            reserves: crate::resource_monitor::ResourceReserves::new(
                v["minFreeDiskMiB"]
                    .as_u64()
                    .ok_or_else(|| io::Error::other("Invalid disk reserve"))?,
                v["minFreeMemoryMiB"]
                    .as_u64()
                    .ok_or_else(|| io::Error::other("Invalid memory reserve"))?,
            )?
            .with_job_memory_mib(
                v["estimatedJobMemoryMiB"]
                    .as_u64()
                    .ok_or_else(|| io::Error::other("Invalid memory estimate"))?,
            )?,
        })
    }
    pub fn destination(&self, source: &Path) -> io::Result<PathBuf> {
        let parent = source
            .parent()
            .ok_or_else(|| io::Error::other("Source parent unavailable"))?;
        let name = source
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| io::Error::other("Invalid source name"))?;
        let directory = if self.destination_mode == "input" {
            parent.to_owned()
        } else {
            parent.join(&self.folder)
        };
        Ok(directory.join(format!("{name}.7z")))
    }
}
#[derive(Debug)]
pub enum ArchiveOutcome {
    Created {
        destination: PathBuf,
        intent: PathBuf,
        cleanup_warning: Option<String>,
        cleanup_review: Vec<String>,
    },
    Kept,
}
/// Read-only cleanup assessment. Archive publication proves file bytes, but
/// does not prove restoration of all NTFS security, timestamps and attributes.
/// Consequently this function never grants removal authority.
pub fn review_original_cleanup(
    receipt: &ArchiveEvidence,
    cancel: &AtomicBool,
) -> io::Result<Vec<String>> {
    let source = SourceSnapshot::capture(receipt.source_path(), cancel)?;
    if &source.identity != receipt.source_identity() {
        return Err(io::Error::other("Source changed since conversion"));
    }
    let source_pin = source.pin_read_only(cancel)?;
    let output = SourceSnapshot::capture(receipt.destination(), cancel)?;
    if !same_verified_output(&output.identity, receipt.output_identity()) {
        return Err(io::Error::other("Output changed since conversion"));
    }
    let output_pin = output.pin_read_only(cancel)?;
    let mut reasons=vec!["Archive verification does not establish restoration of the original filesystem security, timestamps, and attributes.".to_owned()];
    if let Err(error) = crate::original_eligibility::verify_single_stream_and_link(source.path()) {
        reasons.push(format!("Original streams or links require review: {error}"));
    }
    source_pin.assert_unchanged(cancel)?;
    output_pin.assert_unchanged(cancel)?;
    Ok(reasons)
}
/// Caller must have entered the private post-conversion phase. The batch gate,
/// catalog read lease and identity pins cover all operations. No deletion occurs.
pub fn archive_protected(
    coordinator: &BatchCoordinator,
    catalog: &DropState,
    file_id: &str,
    receipt: &ArchiveEvidence,
    policy: &ArchivePolicy,
    seven_zip: &Path,
    scratch: &Path,
    journal: &Path,
    preview_tools: Option<crate::archive_preview::Tools<'_>>,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<ArchiveOutcome> {
    let _batch = coordinator.lock_for_original_action()?;
    let (path, _read) = catalog
        .begin_catalog_read(file_id)
        .map_err(io::Error::other)?;
    if !seven_zip.is_absolute() || !scratch.is_absolute() || !journal.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Archive authorization mismatch",
        ));
    }
    if receipt.intent_path().parent() != Some(journal) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Archive journal does not match conversion",
        ));
    }
    let source = SourceSnapshot::capture(&path, cancel)?;
    if &source.identity != receipt.source_identity() {
        return Err(io::Error::other("Source changed after conversion"));
    }
    let source_pin = source.pin_read_only(cancel)?;
    let output = SourceSnapshot::capture(receipt.destination(), cancel)?;
    if !same_verified_output(&output.identity, receipt.output_identity()) {
        return Err(io::Error::other("Output changed after conversion"));
    }
    let output_pin = output.pin_read_only(cancel)?;
    if policy.keep_if_not_smaller && output.identity.size >= source.identity.size {
        return Ok(ArchiveOutcome::Kept);
    }
    let destination = policy.destination(&path)?;
    let journal_guard = crate::output_commit::journal_io::LockedDirectory::open(journal)?;
    let action_id = uuid::Uuid::new_v4().to_string();
    archive_record(
        &journal_guard,
        journal,
        &action_id,
        "pending",
        receipt,
        &destination,
    )?;
    let dest_dir = destination
        .parent()
        .ok_or_else(|| io::Error::other("Archive destination unavailable"))?;
    let _parent_guard;
    let _child_guards;
    if policy.destination_mode == "input" {
        _parent_guard = Some(crate::output_commit::journal_io::LockedDirectory::open(
            dest_dir,
        )?);
        _child_guards = None;
    } else {
        _parent_guard = None;
        _child_guards = Some(crate::original_auto_move::prepare_subfolder(
            &path,
            &destination,
        )?);
    }
    let needed = crate::resource_estimate::JobResources {
        memory_bytes: 256 * 1024 * 1024,
        temporary_bytes: source.identity.size.saturating_mul(2).saturating_add(
            if policy.include_preview {
                64 * 1024 * 1024
            } else {
                0
            },
        ),
        output_bytes: source.identity.size.saturating_mul(2).saturating_add(
            if policy.include_preview {
                16 * 1024 * 1024
            } else {
                0
            },
        ),
    };
    let zero = crate::resource_estimate::JobResources {
        memory_bytes: 0,
        temporary_bytes: 0,
        output_bytes: 0,
    };
    crate::resource_monitor::probe_resources(dest_dir, scratch, needed, zero, policy.reserves)?;
    let preview = if policy.include_preview {
        let tools = preview_tools.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "Archive preview tools unavailable",
            )
        })?;
        Some(crate::archive_preview::generate(
            receipt, scratch, journal, tools, cancel, timeout,
        )?)
    } else {
        None
    };
    let archive = archive_create::create_archive_with_preview(
        &path,
        preview.as_ref().map(|p| p.path.as_path()),
        seven_zip,
        scratch,
        policy.compression,
        policy.threads,
        cancel,
        timeout,
    )?;
    source_pin.assert_unchanged(cancel)?;
    output_pin.assert_unchanged(cancel)?;
    let prepared = archive_publish::prepare_archive_with_reserves(
        &path,
        &archive,
        dest_dir,
        journal,
        scratch,
        seven_zip,
        cancel,
        timeout,
        policy.reserves,
    )?;
    source_pin.assert_unchanged(cancel)?;
    output_pin.assert_unchanged(cancel)?;
    let intent = archive_publish::publish_archive(prepared, &destination, cancel)?;
    source_pin.assert_unchanged(cancel)?;
    output_pin.assert_unchanged(cancel)?;
    archive_record(
        &journal_guard,
        journal,
        &action_id,
        "published",
        receipt,
        &destination,
    )
    .map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("Archive was published; action completion requires review: {e}"),
        )
    })?;
    let published = SourceSnapshot::capture(&destination, cancel)?;
    let published_pin = published.pin_read_only(cancel)?;
    let protected = [
        source.identity.clone(),
        output.identity.clone(),
        published.identity.clone(),
    ];
    let mut warnings = Vec::new();
    if let Err(error) = archive.cleanup(&protected) {
        warnings.push(format!("Archive scratch retained: {error}"));
    }
    if let Some(preview) = preview {
        if let Err(error) = preview.cleanup(&protected) {
            warnings.push(format!("Preview scratch retained: {error}"));
        }
    }
    published_pin.assert_unchanged(cancel)?;
    let cleanup_review = review_original_cleanup(receipt, cancel)
        .unwrap_or_else(|error| vec![format!("Original cleanup could not be assessed: {error}")]);
    Ok(ArchiveOutcome::Created {
        destination,
        intent,
        cleanup_warning: if warnings.is_empty() {
            None
        } else {
            Some(warnings.join("; "))
        },
        cleanup_review,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn cleanup_assessment_requires_review_for_extra_streams() {
        let root = std::env::temp_dir().join(format!(
            "jxl-archive-stream-review-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.psd");
        fs::write(&source, b"original").unwrap();
        fs::write(root.join("source.psd:extra"), b"special").unwrap();
        let cancel = AtomicBool::new(false);
        let stage =
            crate::output_transaction::StagedOutput::create(&root, &root.join("journal")).unwrap();
        stage.write_bounded(b"output", 32, &cancel).unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = crate::output_commit::commit_png(
            crate::pixel_conversion::ConvertedStage::fixture(
                stage,
                verified,
                source.clone(),
                snapshot,
            ),
            &source,
            &root.join("output.jxl"),
            &cancel,
        )
        .unwrap();
        let reasons = review_original_cleanup(&receipt.archive_evidence(), &cancel).unwrap();
        assert!(reasons.iter().any(|r| r.contains("streams or links")));
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read(root.join("source.psd:extra")).unwrap(), b"special");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn changed_output_blocks_archive_and_preserves_source() {
        let root =
            std::env::temp_dir().join(format!("jxl-archive-changed-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
        fs::write(&source, b"x").unwrap();
        let cancel = AtomicBool::new(false);
        let journal = root.join("journal");
        let stage = crate::output_transaction::StagedOutput::create(&root, &journal).unwrap();
        stage.write_bounded(b"output", 32, &cancel).unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = crate::output_commit::commit_png(
            crate::pixel_conversion::ConvertedStage::fixture(
                stage,
                verified,
                source.clone(),
                snapshot,
            ),
            &source,
            &root.join("output.jxl"),
            &cancel,
        )
        .unwrap();
        let catalog = DropState::default();
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&[source.clone()], &[]),
            &catalog,
        )
        .unwrap();
        let value = serde_json::to_value(intake).unwrap();
        let id = value["files"][0]["id"].as_str().unwrap();
        let mut settings =
            serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap();
        settings["protectedOriginalAction"] = "archive".into();
        settings["protectOriginals"] = true.into();
        settings["archiveThumbnail"] = false.into();
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/7za.exe");
        settings["keepOriginalIfNotSmaller"] = true.into();
        let keep_policy = ArchivePolicy::from_settings(
            &crate::settings::Settings::parse(settings.clone()).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            archive_protected(
                &BatchCoordinator::default(),
                &catalog,
                id,
                &receipt.archive_evidence(),
                &keep_policy,
                &tool,
                &root,
                &journal,
                None,
                &cancel,
                Duration::from_secs(30)
            )
            .unwrap(),
            ArchiveOutcome::Kept
        ));
        assert!(!root.join("_JXLBC_Originals").exists());
        settings["keepOriginalIfNotSmaller"] = false.into();
        let policy =
            ArchivePolicy::from_settings(&crate::settings::Settings::parse(settings).unwrap())
                .unwrap();
        fs::write(root.join("output.jxl"), b"tampered").unwrap();
        assert!(archive_protected(
            &BatchCoordinator::default(),
            &catalog,
            id,
            &receipt.archive_evidence(),
            &policy,
            &tool,
            &root,
            &journal,
            None,
            &cancel,
            Duration::from_secs(30)
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), b"x");
        assert!(!root.join("_JXLBC_Originals/source.exr.7z").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn verified_archive_is_published_without_removing_original_and_collisions_fail_closed() {
        let root =
            std::env::temp_dir().join(format!("jxl-protected-archive-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/7za.exe");
        assert!(tool.is_file());
        let source = root.join("source.psd");
        fs::write(&source, b"protected original fixture").unwrap();
        let cancel = AtomicBool::new(false);
        let journal = root.join("journal");
        let stage = crate::output_transaction::StagedOutput::create(&root, &journal).unwrap();
        stage.write_bounded(b"jxl", 32, &cancel).unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = crate::output_commit::commit_png(
            crate::pixel_conversion::ConvertedStage::fixture(
                stage,
                verified,
                source.clone(),
                snapshot,
            ),
            &source,
            &root.join("output.jxl"),
            &cancel,
        )
        .unwrap();
        let catalog = DropState::default();
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&[source.clone()], &[]),
            &catalog,
        )
        .unwrap();
        let value = serde_json::to_value(intake).unwrap();
        let id = value["files"][0]["id"].as_str().unwrap();
        let mut settings =
            serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap();
        settings["protectedOriginalAction"] = "archive".into();
        settings["archiveThumbnail"] = false.into();
        settings["archivePreset"] = "fast".into();
        settings["archiveThreads"] = 1.into();
        settings["keepOriginalIfNotSmaller"] = false.into();
        let policy =
            ArchivePolicy::from_settings(&crate::settings::Settings::parse(settings).unwrap())
                .unwrap();
        let destination = policy.destination(&source).unwrap();
        fs::create_dir(destination.parent().unwrap()).unwrap();
        fs::write(&destination, b"occupied").unwrap();
        let coordinator = BatchCoordinator::default();
        assert!(archive_protected(
            &coordinator,
            &catalog,
            id,
            &receipt.archive_evidence(),
            &policy,
            &tool,
            &root,
            &journal,
            None,
            &cancel,
            Duration::from_secs(30)
        )
        .is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"occupied");
        assert_eq!(fs::read(&source).unwrap(), b"protected original fixture");
        fs::remove_file(&destination).unwrap();
        let outcome = archive_protected(
            &coordinator,
            &catalog,
            id,
            &receipt.archive_evidence(),
            &policy,
            &tool,
            &root,
            &journal,
            None,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        assert!(
            matches!(outcome, ArchiveOutcome::Created {ref cleanup_review,..} if cleanup_review.iter().any(|r|r.contains("filesystem security")))
        );
        assert!(destination.exists());
        assert_eq!(fs::read(&source).unwrap(), b"protected original fixture");
        assert!(root.join("output.jxl").exists());
        let cancel = AtomicBool::new(true);
        assert!(archive_protected(
            &coordinator,
            &catalog,
            id,
            &receipt.archive_evidence(),
            &policy,
            &tool,
            &root,
            &journal,
            None,
            &cancel,
            Duration::from_secs(30)
        )
        .is_err());
        assert!(source.exists());
        let review = review_archive_actions(&journal).unwrap();
        assert!(review.iter().any(|(_, s)| *s == "pending-needs-review"));
        assert!(review.iter().any(|(_, s)| *s == "published-needs-review"));
        assert_eq!(review_archive_actions(&journal).unwrap(), review);
        let published = fs::read_dir(&journal)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("protected-archive-")
                    && p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .ends_with("-published.json")
            })
            .unwrap();
        fs::write(published, b"malformed").unwrap();
        assert!(review_archive_actions(&journal)
            .unwrap()
            .iter()
            .any(|(_, s)| *s == "invalid-needs-review"));
        assert_eq!(fs::read(&source).unwrap(), b"protected original fixture");
        fs::remove_dir_all(root).unwrap();
    }
}
#[derive(serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArchiveActionRecord {
    version: u8,
    id: String,
    phase: String,
    source: PathBuf,
    output: PathBuf,
    destination: PathBuf,
    source_identity: crate::source_identity::SourceIdentity,
    output_identity: crate::source_identity::SourceIdentity,
    recovery: String,
    original: String,
}
/// Read-only untrusted inventory; never opens referenced paths or resumes work.
pub fn review_archive_actions(root: &Path) -> io::Result<Vec<(String, &'static str)>> {
    use std::{
        collections::{BTreeMap, BTreeSet},
        io::Read,
        path::Component,
    };
    let guard = crate::output_commit::journal_io::LockedDirectory::open(root)?;
    let mut groups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (index, entry) in std::fs::read_dir(root)?.enumerate() {
        if index >= 100000 {
            return Err(io::Error::other("Archive review limit exceeded"));
        }
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(tail) = name.strip_prefix("protected-archive-") else {
            continue;
        };
        if tail.len() < 38 || !tail.is_char_boundary(36) {
            groups
                .entry(name.into())
                .or_default()
                .insert("invalid".into());
            continue;
        }
        let (id, rest) = tail.split_at(36);
        let phase = rest.strip_prefix('-').and_then(|s| s.strip_suffix(".json"));
        if !uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id)
            || !matches!(phase, Some("pending" | "published"))
        {
            groups
                .entry(name.into())
                .or_default()
                .insert("invalid".into());
            continue;
        }
        groups
            .entry(id.into())
            .or_default()
            .insert(phase.unwrap().into());
    }
    let mut reviews = Vec::new();
    for (id, phases) in groups {
        let mut valid = phases.contains("pending") && !phases.contains("invalid");
        let mut baseline = None;
        for phase in phases.iter().filter(|p| p.as_str() != "invalid") {
            let path = root.join(format!("protected-archive-{id}-{phase}.json"));
            let mut bytes = Vec::new();
            let read = guard
                .read_locked(&path)
                .and_then(|f| f.take(65537).read_to_end(&mut bytes));
            let parsed = if read.is_ok() && bytes.len() <= 65536 {
                serde_json::from_slice::<ArchiveActionRecord>(&bytes).ok()
            } else {
                None
            };
            let Some(mut record) = parsed else {
                valid = false;
                continue;
            };
            let paths = [&record.source, &record.output, &record.destination];
            let valid_paths = paths.iter().all(|p| {
                p.is_absolute()
                    && p.components()
                        .all(|c| !matches!(c, Component::CurDir | Component::ParentDir))
                    && p.to_str()
                        .is_some_and(|s| s.encode_utf16().count() <= 32767)
            });
            let valid_identity = |i: &crate::source_identity::SourceIdentity| {
                !i.device.is_empty()
                    && i.device != "0"
                    && !i.inode.is_empty()
                    && i.inode != "0"
                    && i.sha256.len() == 64
                    && i.sha256.bytes().all(|v| v.is_ascii_hexdigit())
            };
            if record.version != 1
                || record.id != id
                || record.phase != *phase
                || record.recovery != "review-only"
                || record.original != "retained"
                || !valid_paths
                || record.source == record.output
                || record.source == record.destination
                || record.output == record.destination
                || !valid_identity(&record.source_identity)
                || !valid_identity(&record.output_identity)
            {
                valid = false;
            }
            record.phase.clear();
            if let Some(ref prior) = baseline {
                if prior != &record {
                    valid = false;
                }
            } else {
                baseline = Some(record);
            }
        }
        reviews.push((
            id,
            if !valid {
                "invalid-needs-review"
            } else if phases.contains("published") {
                "published-needs-review"
            } else {
                "pending-needs-review"
            },
        ));
    }
    Ok(reviews)
}

#[cfg(all(test, windows))]
mod archive_recovery_tests {
    use super::*;
    use std::{fs, sync::atomic::AtomicBool};

    #[test]
    fn duplicate_attempts_and_interrupted_publication_are_review_only() {
        let root =
            std::env::temp_dir().join(format!("jxl-archive-recovery-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let output = root.join("output.jxl");
        let archive = root.join("original.7z");
        fs::write(&source, b"original").unwrap();
        fs::write(&output, b"converted").unwrap();
        fs::write(&archive, b"existing archive").unwrap();
        let cancel = AtomicBool::new(false);
        let sid = SourceSnapshot::capture(&source, &cancel)
            .unwrap()
            .identity
            .clone();
        let oid = SourceSnapshot::capture(&output, &cancel)
            .unwrap()
            .identity
            .clone();
        let first = uuid::Uuid::new_v4().to_string();
        let second = uuid::Uuid::new_v4().to_string();
        let orphan = uuid::Uuid::new_v4().to_string();
        let record = |id: &str, phase: &str| serde_json::json!({"version":1,"id":id,"phase":phase,"source":source,"output":output,"destination":archive,"sourceIdentity":sid,"outputIdentity":oid,"recovery":"review-only","original":"retained"});
        let write = |id: &str, phase: &str| {
            fs::write(
                root.join(format!("protected-archive-{id}-{phase}.json")),
                serde_json::to_vec(&record(id, phase)).unwrap(),
            )
            .unwrap()
        };
        write(&first, "pending"); // Crash before publication.
        write(&second, "pending");
        write(&second, "published"); // Retry with a distinct journal ID.
        write(&orphan, "published"); // A completion without intent is untrusted.
        let first_read = review_archive_actions(&root).unwrap();
        assert!(first_read.contains(&(first.clone(), "pending-needs-review")));
        assert!(first_read.contains(&(second.clone(), "published-needs-review")));
        assert!(first_read.contains(&(orphan.clone(), "invalid-needs-review")));
        assert_eq!(first_read, review_archive_actions(&root).unwrap());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read(&output).unwrap(), b"converted");
        assert_eq!(fs::read(&archive).unwrap(), b"existing archive");
        let collision = uuid::Uuid::new_v4().to_string();
        let mut conflicting = record(&collision, "pending");
        conflicting["destination"] = serde_json::to_value(&output).unwrap();
        fs::write(
            root.join(format!("protected-archive-{collision}-pending.json")),
            serde_json::to_vec(&conflicting).unwrap(),
        )
        .unwrap();
        assert!(review_archive_actions(&root)
            .unwrap()
            .contains(&(collision, "invalid-needs-review")));
        let duplicate = uuid::Uuid::new_v4().to_string();
        let mut duplicate_fields = serde_json::to_string(&record(&duplicate, "pending")).unwrap();
        duplicate_fields.insert_str(1, "\"phase\":\"published\",");
        fs::write(
            root.join(format!("protected-archive-{duplicate}-pending.json")),
            duplicate_fields,
        )
        .unwrap();
        assert!(review_archive_actions(&root)
            .unwrap()
            .contains(&(duplicate, "invalid-needs-review")));
        fs::remove_dir_all(root).unwrap();
    }
}
