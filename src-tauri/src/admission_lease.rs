//! Cross-process serialization for batch admission, recovery and source actions.
//! Never authorizes filesystem mutation; protects review-before-action ordering.
use crate::output_commit::journal_io::LockedDirectory;
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::Duration,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

pub(crate) struct AdmissionLease {
    _directory: LockedDirectory,
    _file: File,
}

pub(crate) fn acquire(root: &Path) -> io::Result<AdmissionLease> {
    open_lock(root, true)
}

/// A background move may briefly own the lease when the user confirms a batch.
/// Only foreground batch starts wait. Other callers still fail immediately.
pub(crate) fn acquire_for_batch(root: &Path) -> io::Result<AdmissionLease> {
    retry_batch_lock(root, std::thread::sleep)
}

fn retry_batch_lock(root: &Path, mut wait: impl FnMut(Duration)) -> io::Result<AdmissionLease> {
    // Allow roughly ten seconds for verification of a large original to finish.
    for delay_ms in [25, 50, 100]
        .into_iter()
        .chain(std::iter::repeat_n(200, 49))
    {
        match acquire(root) {
            Err(error) if matches!(error.raw_os_error(), Some(32 | 33)) => {
                wait(Duration::from_millis(delay_ms));
            }
            result => return result,
        }
    }
    acquire(root)
}

/// Startup initializes the lock. A status query must never create it or
/// inspect checkpoints without it, even when startup is still in progress.
pub(crate) fn acquire_for_status(root: &Path) -> io::Result<AdmissionLease> {
    open_lock(root, false)
}

fn open_lock(root: &Path, initialize: bool) -> io::Result<AdmissionLease> {
    let directory = LockedDirectory::open(root)?;
    let file = OpenOptions::new()
        .read(true)
        .write(initialize)
        .create(initialize)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root.join("batch-admission-v1.lock"))?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other("Batch admission lock is ambiguous"));
    }
    Ok(AdmissionLease {
        _directory: directory,
        _file: file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_waits_for_a_contended_lease_then_owns_it_exclusively() {
        let root = std::env::temp_dir().join(format!("jxl-batch-lock-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let mut held = Some(acquire(&root).unwrap());
        let batch = retry_batch_lock(&root, |_| drop(held.take().unwrap())).unwrap();
        assert!(held.is_none());
        assert!(acquire(&root).is_err());
        drop(batch);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn batch_stops_waiting_if_the_lease_stays_busy() {
        let root = std::env::temp_dir().join(format!("jxl-batch-lock-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let held = acquire(&root).unwrap();
        let mut waited = Duration::ZERO;
        let result = retry_batch_lock(&root, |delay| waited += delay);
        assert!(matches!(result, Err(e) if e.raw_os_error() == Some(32)));
        assert_eq!(waited, Duration::from_millis(9_975));
        drop(held);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn batch_does_not_retry_an_unavailable_directory() {
        let missing = std::env::temp_dir().join(format!("jxl-missing-{}", uuid::Uuid::new_v4()));
        let result = retry_batch_lock(&missing, |_| panic!("unexpected retry"));
        assert!(result.is_err());
    }

    #[test]
    fn installer_and_nested_uninstaller_exclude_batch_in_both_directions() {
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};

        let root =
            std::env::temp_dir().join(format!("jxl-installer-lock-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        // Mirror the CreateFileW arguments in nsis/batch-guard.nsh.
        let guard = || {
            OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(root.join("batch-admission-v1.lock"))
        };
        let batch = acquire(&root).unwrap();
        assert!(guard().is_err());
        drop(batch);
        let installer = guard().unwrap();
        let uninstaller = guard().unwrap();
        assert!(acquire(&root).is_err());
        drop(uninstaller);
        assert!(acquire(&root).is_err());
        drop(installer);
        assert!(acquire(&root).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_admission_is_denied_and_restart_can_acquire() {
        let root =
            std::env::temp_dir().join(format!("jxl-admission-lock-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let lease = acquire(&root).unwrap();
        assert!(acquire(&root).is_err());
        drop(lease);
        assert!(acquire(&root).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }
}
