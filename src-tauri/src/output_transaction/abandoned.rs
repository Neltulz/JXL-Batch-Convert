//! Conservative cleanup of uncommitted stages after an interrupted batch.
//! Call only while holding the cross-process batch admission lease.
use super::{is_private_stage_path, LockedDirectory, OwnershipRecord, StagedOutput};
use crate::{admission_lease::AdmissionLease, source_identity::fingerprint};
use std::{
    collections::HashSet,
    fs,
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

const MAX_RECORD: u64 = 64 * 1024;
const MAX_ENTRIES: usize = 100_000;

fn read_json<T: serde::de::DeserializeOwned>(file: &mut fs::File) -> io::Result<T> {
    let mut bytes = Vec::new();
    file.take(MAX_RECORD + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err(io::Error::other("Recovery record exceeds size limit"));
    }
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

fn key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase()
}

pub(super) fn creator_exited(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    if pid == 0 {
        return false;
    }
    // The caller holds the admission lease, so this process cannot have a
    // batch using its private stages. This includes a previous batch whose
    // cleanup was delayed by a transient lock.
    if pid == std::process::id() {
        return true;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        // ERROR_INVALID_PARAMETER means there is no such process. Access denied
        // and all other uncertainty must keep the file.
        return io::Error::last_os_error().raw_os_error() == Some(87);
    }
    let mut exit_code = 259;
    let ok = unsafe { GetExitCodeProcess(handle, &mut exit_code) };
    unsafe {
        CloseHandle(handle);
    }
    ok != 0 && exit_code != 259
}

/// Only stages without *any* publication record are eligible. A damaged or
/// unreadable publication record aborts cleanup rather than guessing.
pub(crate) fn cleanup_abandoned(journal: &Path, _lease: &AdmissionLease) -> io::Result<usize> {
    let guard = LockedDirectory::open(journal)?;
    let mut entries = Vec::new();
    for item in fs::read_dir(journal)? {
        if entries.len() >= MAX_ENTRIES {
            return Err(io::Error::other("Too many recovery records"));
        }
        entries.push(item?.path());
    }
    let mut published = HashSet::new();
    for path in &entries {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| io::Error::other("Invalid recovery record name"))?;
        if name.ends_with(".intent.json") || name.ends_with(".attempt.json") {
            let mut file = guard.read_locked(path)?;
            let record: serde_json::Value = read_json(&mut file)?;
            let stage = record
                .get("stage")
                .and_then(|v| v.as_str())
                .ok_or_else(|| io::Error::other("Publication record lacks a stage"))?;
            published.insert(key(Path::new(stage)));
        }
    }
    let mut removed = 0;
    for path in entries {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        if !uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
            continue;
        }
        let Ok(mut file) = guard.read_locked(&path) else {
            continue;
        };
        let Ok(identity) = fingerprint(&file, &AtomicBool::new(false)) else {
            continue;
        };
        if file.rewind().is_err() {
            continue;
        }
        let Ok(record) = read_json::<OwnershipRecord>(&mut file) else {
            continue;
        };
        if record.version != 1
            || record.id != id
            || !is_private_stage_path(&record.path, id)
            || published.contains(&key(&record.path))
            || !creator_exited(record.pid)
        {
            continue;
        }
        drop(file);
        let stage = StagedOutput {
            record,
            publication: None,
            cleanup: None,
            transfer_workspace: None,
            journal_path: PathBuf::from(&path),
            journal_directory_identity: guard.identity().clone(),
            journal_record_identity: identity,
        };
        let cancel = AtomicBool::new(false);
        match crate::retry::retry_locked(&cancel, || {
            crate::iff_preview_cleanup::remove_owned(&stage, None)
        }) {
            Ok(()) => {
                removed += 1;
                // Windows refuses disposition of nonempty directories; both
                // calls verify the opened directory identity before removal.
                if let Some(batch) = stage.path().parent() {
                    if super::drive_stage::remove_empty_directory(batch).is_ok() {
                        if let Some(root) = batch.parent() {
                            let _ = super::drive_stage::remove_empty_directory(root);
                        }
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // The output may already have been removed before a crash or
                // before its journal could be deleted. Keep its record, but
                // dispose of the identity-checked directories if still empty.
                if let Some(batch) = stage.path().parent() {
                    if super::drive_stage::remove_empty_directory(batch).is_ok() {
                        if let Some(root) = batch.parent() {
                            let _ = super::drive_stage::remove_empty_directory(root);
                        }
                    }
                }
            }
            Err(error) => eprintln!(
                "[JXL] Abandoned stage retained at {}: {error}",
                stage.path().display()
            ),
        }
    }
    removed += super::scratch_recovery::cleanup(journal, &guard, &published)?;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn cleans_only_unpublished_dead_process_stages() {
        let root = std::env::temp_dir().join(format!("jxl-recovery-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let journal = root.join("journal");
        fs::create_dir(&journal).unwrap();
        let drive = super::super::drive_root(&root).unwrap();
        let stable = drive.join("_JXLBC_Temp");
        fs::create_dir_all(&stable).unwrap();
        let batch = stable.join(format!("batch-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&batch).unwrap();
        let stage = StagedOutput::create(&batch, &journal).unwrap();
        fs::write(stage.path(), b"partial encoded data").unwrap();
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(stage.journal_path()).unwrap()).unwrap();
        record["pid"] = u32::MAX.into();
        fs::write(stage.journal_path(), serde_json::to_vec(&record).unwrap()).unwrap();
        let protected = StagedOutput::create(&batch, &journal).unwrap();
        fs::write(protected.path(), b"publication candidate").unwrap();
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(protected.journal_path()).unwrap()).unwrap();
        record["pid"] = u32::MAX.into();
        fs::write(
            protected.journal_path(),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        let active = StagedOutput::create(&batch, &journal).unwrap();
        fs::write(active.path(), b"active conversion").unwrap();
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(active.journal_path()).unwrap()).unwrap();
        record["pid"] = 4.into(); // Windows System process: running or access denied.
        fs::write(active.journal_path(), serde_json::to_vec(&record).unwrap()).unwrap();
        let previous = StagedOutput::create(&batch, &journal).unwrap();
        fs::write(previous.path(), b"previous batch in this process").unwrap();
        let empty_batch = stable.join(format!("batch-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&empty_batch).unwrap();
        let missing = StagedOutput::create(&empty_batch, &journal).unwrap();
        fs::remove_file(missing.path()).unwrap();
        let intent = journal.join(format!("{}.intent.json", uuid::Uuid::new_v4()));
        let lease = crate::admission_lease::acquire(&root).unwrap();
        fs::write(&intent, b"damaged").unwrap();
        assert!(cleanup_abandoned(&journal, &lease).is_err());
        assert!(stage.path().exists());
        fs::File::create(&intent)
            .unwrap()
            .write_all(
                serde_json::to_string(&serde_json::json!({"stage":protected.path()}))
                    .unwrap()
                    .as_bytes(),
            )
            .unwrap();
        assert_eq!(cleanup_abandoned(&journal, &lease).unwrap(), 2);
        assert!(!stage.path().exists());
        assert!(!previous.path().exists());
        assert!(!empty_batch.exists());
        assert!(protected.path().exists());
        assert!(active.path().exists());
        drop(lease);
        fs::remove_file(protected.path()).unwrap();
        fs::remove_file(protected.journal_path()).unwrap();
        fs::remove_file(active.path()).unwrap();
        fs::remove_file(active.journal_path()).unwrap();
        fs::remove_file(missing.journal_path()).unwrap();
        fs::remove_file(intent).unwrap();
        fs::remove_dir(&batch).unwrap();
        let _ = fs::remove_dir(&stable);
        fs::remove_dir_all(root).unwrap();
    }
}
