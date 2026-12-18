//! Recover only recorded and identity-verified decoder intermediates.
use super::{
    abandoned::creator_exited,
    drive_stage::{remove_empty_directory, remove_owned, Entry, ScratchRecord},
    is_private_stage_path, LockedDirectory,
};
use crate::source_identity::fingerprint;
use std::{
    collections::HashSet,
    fs,
    io::{self, Read, Seek},
    path::{Component, Path},
    sync::atomic::AtomicBool,
};

fn private_child(record: &ScratchRecord) -> bool {
    // Use the same drive-root and batch-name check as encoded stages.
    let marker = "00000000-0000-4000-8000-000000000000";
    if !is_private_stage_path(&record.batch.join(format!(".jxl-{marker}.tmp.jxl")), marker) {
        return false;
    }
    let Ok(relative) = record.path.strip_prefix(&record.batch) else {
        return false;
    };
    !relative.as_os_str().is_empty()
        && relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

pub(super) fn cleanup(
    journal: &Path,
    guard: &LockedDirectory,
    published: &HashSet<String>,
) -> io::Result<usize> {
    let mut candidates = Vec::new();
    for item in fs::read_dir(journal)? {
        if candidates.len() >= 100_000 {
            return Err(io::Error::other("Too many scratch records"));
        }
        let path = item?.path();
        let Some(id) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".scratch.json"))
        else {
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
        let mut bytes = Vec::new();
        if (&mut file).take(65_537).read_to_end(&mut bytes).is_err() || bytes.len() > 65_536 {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<ScratchRecord>(&bytes) else {
            continue;
        };
        if record.version != 1 || !private_child(&record) || !creator_exited(record.pid) {
            continue;
        }
        let key = record
            .path
            .to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase();
        if published.contains(&key) {
            continue;
        }
        candidates.push((record, path, identity));
    }
    // Remove files and nested directories before their parents.
    candidates.sort_by_key(|(record, _, _)| std::cmp::Reverse(record.path.components().count()));
    let mut removed = 0;
    let mut batches = HashSet::new();
    for (record, evidence, identity) in candidates {
        let cancel = AtomicBool::new(false);
        let result =
            crate::retry::retry_locked(&cancel, || remove_owned(&record.path, &record.entry));
        let gone = match result {
            Ok(()) => {
                removed += 1;
                true
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // A second ownership record may describe the same intermediate.
                // Only discard it when its parent still exists and is locked.
                record
                    .path
                    .parent()
                    .and_then(|parent| LockedDirectory::open(parent).ok())
                    .is_some_and(|_guard| matches!(record.path.try_exists(), Ok(false)))
            }
            Err(_) => false,
        };
        if gone {
            // The record is itself deleted only through its checked identity.
            let _ = remove_owned(&evidence, &Entry::File(identity));
            batches.insert(record.batch);
        }
    }
    for batch in batches {
        if remove_empty_directory(&batch).is_ok() {
            if let Some(root) = batch.parent() {
                let _ = remove_empty_directory(root);
            }
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removes_recorded_intermediate_but_not_a_changed_file() {
        let root =
            std::env::temp_dir().join(format!("jxl-scratch-recovery-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let journal = root.join("journal");
        fs::create_dir(&journal).unwrap();
        let drive = super::super::drive_root(&root).unwrap();
        let stable = drive.join("_JXLBC_Temp");
        fs::create_dir_all(&stable).unwrap();
        let batch = stable.join(format!("batch-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&batch).unwrap();
        let good = batch.join("decoded.pam");
        let changed = batch.join("changed.pam");
        for path in [&good, &changed] {
            fs::write(path, b"owned intermediate").unwrap();
            let identity =
                fingerprint(&fs::File::open(path).unwrap(), &AtomicBool::new(false)).unwrap();
            let record = ScratchRecord {
                version: 1,
                pid: std::process::id(),
                batch: batch.clone(),
                path: path.to_owned(),
                entry: Entry::File(identity),
            };
            fs::write(
                journal.join(format!("{}.scratch.json", uuid::Uuid::new_v4())),
                serde_json::to_vec(&record).unwrap(),
            )
            .unwrap();
        }
        let partial = batch.join("partial.png");
        let replaced = batch.join("replaced.png");
        for path in [&partial, &replaced] {
            fs::write(path, b"").unwrap();
            let identity =
                fingerprint(&fs::File::open(path).unwrap(), &AtomicBool::new(false)).unwrap();
            let record = ScratchRecord {
                version: 1,
                pid: std::process::id(),
                batch: batch.clone(),
                path: path.to_owned(),
                entry: Entry::MutableFile((identity.device, identity.inode)),
            };
            fs::write(
                journal.join(format!("{}.scratch.json", uuid::Uuid::new_v4())),
                serde_json::to_vec(&record).unwrap(),
            )
            .unwrap();
            if path == &partial {
                fs::write(
                    journal.join(format!("{}.scratch.json", uuid::Uuid::new_v4())),
                    serde_json::to_vec(&record).unwrap(),
                )
                .unwrap();
            }
        }
        fs::write(&partial, b"partially decoded").unwrap();
        let original = batch.join("original-renamed.png");
        fs::rename(&replaced, &original).unwrap();
        fs::write(&replaced, b"replacement").unwrap();
        fs::write(&changed, b"different contents").unwrap();
        let lease = crate::admission_lease::acquire(&root).unwrap();
        assert_eq!(
            super::super::abandoned::cleanup_abandoned(&journal, &lease).unwrap(),
            2
        );
        assert!(!good.exists());
        assert!(!partial.exists());
        assert_eq!(fs::read_dir(&journal).unwrap().count(), 2);
        assert_eq!(fs::read(&replaced).unwrap(), b"replacement");
        assert_eq!(fs::read(&changed).unwrap(), b"different contents");
        drop(lease);
        fs::remove_file(changed).unwrap();
        fs::remove_file(replaced).unwrap();
        fs::remove_file(original).unwrap();
        fs::remove_dir(&batch).unwrap();
        let _ = fs::remove_dir(&stable);
        fs::remove_dir_all(root).unwrap();
    }
}
