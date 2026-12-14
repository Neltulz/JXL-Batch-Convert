//! Explicit, private, same-directory checkpoint archival. No IPC or auto-resume.
//! Caller must hold the batch/action exclusion gate across this operation.
use crate::source_identity::SourceIdentity;
use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Debug)]
pub enum ArchiveOutcome {
    Archived(PathBuf),
    /// Rename occurred, but an interruption prevents a conclusive response.
    /// The archive path must be reviewed; no automatic restore is attempted.
    NeedsReview(PathBuf),
}

#[cfg(windows)]
pub fn archive(
    root: &Path,
    expected: &SourceIdentity,
    cancel: &AtomicBool,
) -> io::Result<ArchiveOutcome> {
    archive_inner(root, expected, cancel, uuid::Uuid::new_v4(), |_| Ok(()))
}
#[cfg(not(windows))]
pub fn archive(_: &Path, _: &SourceIdentity, _: &AtomicBool) -> io::Result<ArchiveOutcome> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Checkpoint archival requires Windows",
    ))
}

#[cfg(windows)]
fn archive_inner(
    root: &Path,
    expected: &SourceIdentity,
    cancel: &AtomicBool,
    id: uuid::Uuid,
    observe: impl Fn(bool) -> io::Result<()>,
) -> io::Result<ArchiveOutcome> {
    use crate::{
        output_commit::journal_io::LockedDirectory,
        source_identity::{fingerprint, SourceSnapshot},
    };
    use sha2::{Digest, Sha256};
    use std::{
        ffi::OsStr,
        fs::{self, OpenOptions},
        io::{Read, Seek},
        mem::{offset_of, size_of},
        os::windows::{
            ffi::{OsStrExt, OsStringExt},
            fs::OpenOptionsExt,
            io::AsRawHandle,
        },
        ptr,
        sync::atomic::Ordering,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileRenameInfo, GetFinalPathNameByHandleW, SetFileInformationByHandle, DELETE,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_RENAME_INFO,
    };

    if !root.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid checkpoint directory",
        ));
    }
    if !matches!(root.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Checkpoint archival requires a local drive",
        ));
    }
    let guard = LockedDirectory::open(root)?;
    let source = root.join("batch-queue.json");
    let archive = root.join(format!("batch-queue.json.archived-{id}.json"));
    let snapshot = SourceSnapshot::capture(&source, cancel)?;
    if snapshot.identity != *expected || expected.size > 64 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Checkpoint changed or exceeds limit",
        ));
    }
    drop(snapshot);
    let mut file = OpenOptions::new()
        .read(true)
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&source)?;
    if fingerprint(&file, cancel)? != *expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Checkpoint changed before archival",
        ));
    }
    let mut wide = vec![0u16; 32768];
    let len = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle() as _,
            wide.as_mut_ptr(),
            wide.len() as u32,
            0,
        )
    } as usize;
    if len == 0 || len >= wide.len() {
        return Err(io::Error::last_os_error());
    }
    let actual = std::ffi::OsString::from_wide(&wide[..len])
        .to_string_lossy()
        .replace('/', "\\");
    let actual = actual.strip_prefix(r"\\?\").unwrap_or(&actual);
    let wanted = source
        .to_str()
        .ok_or_else(|| io::Error::other("Invalid checkpoint path"))?
        .replace('/', "\\");
    let wanted = wanted.strip_prefix(r"\\?\").unwrap_or(&wanted);
    if !actual.eq_ignore_ascii_case(wanted) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Checkpoint path changed",
        ));
    }
    let mut bytes = Vec::new();
    file.rewind()?;
    (&mut file)
        .take(64 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != expected.size
        || format!("{:x}", Sha256::digest(&bytes)) != expected.sha256
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Checkpoint content changed",
        ));
    }
    crate::queue_recovery::assess(&bytes, &std::collections::HashMap::new())?;
    let mut count = 0usize;
    let mut total = expected.size;
    for (index, entry) in fs::read_dir(root)?.enumerate() {
        if index >= 100_000 {
            return Err(io::Error::other(
                "Checkpoint directory exceeds inventory limit",
            ));
        }
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(io::Error::other("Invalid archive filename"));
        };
        let Some(other) = name
            .strip_prefix("batch-queue.json.archived-")
            .and_then(|v| v.strip_suffix(".json"))
        else {
            continue;
        };
        if !uuid::Uuid::parse_str(other).is_ok_and(|v| v.to_string() == other) {
            return Err(io::Error::other("Invalid existing archive"));
        }
        count += 1;
        let existing = guard.read_locked(&entry.path())?;
        let size = existing.metadata()?.len();
        if size > 64 * 1024 * 1024 {
            return Err(io::Error::other(
                "Existing checkpoint archive exceeds limit",
            ));
        }
        total = total
            .checked_add(size)
            .ok_or_else(|| io::Error::other("Archive size overflow"))?;
        if count >= 32 || total > 128 * 1024 * 1024 {
            return Err(io::Error::other("Checkpoint archive limit reached"));
        }
        let mut archived = Vec::new();
        existing.take(size + 1).read_to_end(&mut archived)?;
        if archived.len() as u64 != size {
            return Err(io::Error::other("Existing checkpoint archive changed"));
        }
        crate::queue_recovery::assess(&archived, &std::collections::HashMap::new())?;
    }
    if total > 128 * 1024 * 1024 {
        return Err(io::Error::other("Checkpoint archive limit reached"));
    }
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Checkpoint archival cancelled",
        ));
    }
    observe(false)?;
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Checkpoint archival cancelled",
        ));
    }
    let target = archive
        .to_str()
        .ok_or_else(|| io::Error::other("Invalid archive path"))?;
    let target = format!(r"\\?\{}", target.strip_prefix(r"\\?\").unwrap_or(target));
    let name: Vec<u16> = OsStr::new(&target).encode_wide().collect();
    let size = offset_of!(FILE_RENAME_INFO, FileName) + (name.len() + 1) * 2;
    let mut storage = vec![0u64; size.div_ceil(size_of::<u64>())];
    let info = storage.as_mut_ptr() as *mut FILE_RENAME_INFO;
    unsafe {
        (*info).Anonymous.ReplaceIfExists = 0;
        (*info).RootDirectory = ptr::null_mut();
        (*info).FileNameLength = (name.len() * 2) as u32;
        ptr::copy_nonoverlapping(name.as_ptr(), (*info).FileName.as_mut_ptr(), name.len());
        if SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileRenameInfo,
            info as _,
            size as u32,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    if observe(true).is_err() {
        return Ok(ArchiveOutcome::NeedsReview(archive));
    }
    Ok(ArchiveOutcome::Archived(archive))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::source_identity::SourceSnapshot;
    use std::fs;
    fn fixture() -> (PathBuf, Vec<u8>, SourceIdentity) {
        let root =
            std::env::temp_dir().join(format!("jxl-checkpoint-archive-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let bytes = serde_json::to_vec(&serde_json::json!({"version":1,"settings":crate::settings::Settings::defaults("",4),"files":[],"states":{},"modified":{}})).unwrap();
        let source = root.join("batch-queue.json");
        fs::write(&source, &bytes).unwrap();
        let identity = SourceSnapshot::capture(&source, &AtomicBool::new(false))
            .unwrap()
            .identity;
        (root, bytes, identity)
    }
    #[test]
    fn collision_cancellation_and_before_rename_failure_preserve_checkpoint() {
        let (root, bytes, identity) = fixture();
        let id = uuid::Uuid::new_v4();
        let target = root.join(format!("batch-queue.json.archived-{id}.json"));
        fs::write(&target, &bytes).unwrap();
        let cancel = AtomicBool::new(false);
        assert!(archive_inner(&root, &identity, &cancel, id, |_| Ok(())).is_err());
        assert_eq!(fs::read(root.join("batch-queue.json")).unwrap(), bytes);
        assert_eq!(fs::read(&target).unwrap(), bytes);
        cancel.store(true, std::sync::atomic::Ordering::Release);
        assert!(
            archive_inner(&root, &identity, &cancel, uuid::Uuid::new_v4(), |_| Ok(())).is_err()
        );
        cancel.store(false, std::sync::atomic::Ordering::Release);
        assert!(
            archive_inner(&root, &identity, &cancel, uuid::Uuid::new_v4(), |after| {
                if after {
                    Ok(())
                } else {
                    Err(io::Error::other("simulated interruption"))
                }
            })
            .is_err()
        );
        assert_eq!(fs::read(root.join("batch-queue.json")).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn successful_and_interrupted_rename_are_reviewable() {
        for interrupted in [false, true] {
            let (root, bytes, identity) = fixture();
            let outcome = archive_inner(
                &root,
                &identity,
                &AtomicBool::new(false),
                uuid::Uuid::new_v4(),
                |after| {
                    if after && interrupted {
                        Err(io::Error::other("interrupted"))
                    } else {
                        Ok(())
                    }
                },
            )
            .unwrap();
            let target = match (interrupted, outcome) {
                (false, ArchiveOutcome::Archived(path))
                | (true, ArchiveOutcome::NeedsReview(path)) => path,
                _ => panic!("wrong outcome"),
            };
            assert!(!root.join("batch-queue.json").exists());
            assert_eq!(fs::read(&target).unwrap(), bytes);
            assert!(crate::queue_recovery::assess(
                &fs::read(target).unwrap(),
                &std::collections::HashMap::new()
            )
            .is_ok());
            fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    fn changed_checkpoint_never_gets_archived() {
        let (root, _, identity) = fixture();
        let source = root.join("batch-queue.json");
        fs::write(&source, b"changed and retained").unwrap();
        assert!(archive(&root, &identity, &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"changed and retained");
        fs::remove_dir_all(root).unwrap();
    }
}
