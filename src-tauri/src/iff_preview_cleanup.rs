//! Cleanup only an app-created, identity-recorded stage. Never
//! recursively deletes directories or cleans decoder-created intermediates.
use crate::{output_transaction::StagedOutput, source_identity::SourceIdentity};
use std::io;

#[cfg(windows)]
pub fn candidate(stage: &StagedOutput, expected: &SourceIdentity) -> io::Result<()> {
    remove_owned(stage, Some(expected))
}

#[cfg(windows)]
pub(crate) fn remove_owned(
    stage: &StagedOutput,
    expected: Option<&SourceIdentity>,
) -> io::Result<()> {
    use crate::{output_commit::journal_io::LockedDirectory, source_identity::fingerprint};
    use std::{
        fs::{File, OpenOptions},
        mem::size_of,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
        path::Path,
        sync::atomic::AtomicBool,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle,
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_GENERIC_READ,
    };
    fn open(path: &Path) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .access_mode(FILE_GENERIC_READ | DELETE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if info.nNumberOfLinks != 1 {
            return Err(io::Error::other("Stage or ownership record has aliases"));
        }
        Ok(file)
    }
    fn delete(file: &File) -> io::Result<()> {
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        let ok = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle() as _,
                FileDispositionInfo,
                &disposition as *const _ as _,
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
    let owned = stage.capture_after_encoding(&AtomicBool::new(false))?;
    if expected.is_some_and(|identity| owned.identity() != identity) {
        return Err(io::Error::other(
            "Preview candidate ownership changed; files retained",
        ));
    }
    let identity = owned.identity().clone();
    drop(owned);
    let stage_parent = stage
        .path()
        .parent()
        .ok_or_else(|| io::Error::other("Stage parent missing"))?;
    let journal_parent = stage
        .journal_path()
        .parent()
        .ok_or_else(|| io::Error::other("Journal parent missing"))?;
    let _stage_directory = LockedDirectory::open(stage_parent)?;
    let journal_directory = LockedDirectory::open(journal_parent)?;
    if journal_directory.identity() != stage.journal_directory_identity() {
        return Err(io::Error::other("Stage journal directory changed"));
    }
    let stage_file = open(stage.path())?;
    let record_file = open(stage.journal_path())?;
    let cancel = AtomicBool::new(false);
    if fingerprint(&stage_file, &cancel)? != identity
        || &fingerprint(&record_file, &cancel)? != stage.journal_record_identity()
    {
        return Err(io::Error::other(
            "Stage or ownership record changed; files retained",
        ));
    }
    delete(&stage_file)?;
    delete(&record_file)?;
    Ok(())
}

#[cfg(not(windows))]
pub fn candidate(_: &StagedOutput, _: &SourceIdentity) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Safe preview cleanup requires Windows",
    ))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{fs, sync::atomic::AtomicBool};
    #[test]
    fn deletes_only_original_verified_stage_and_record() {
        let root = std::env::temp_dir().join(format!("jxl-iff-cleanup-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        let cancel = AtomicBool::new(false);
        stage.write_bounded(b"encoded", 32, &cancel).unwrap();
        let expected = stage
            .capture_after_encoding(&cancel)
            .unwrap()
            .identity()
            .clone();
        candidate(&stage, &expected).unwrap();
        assert!(!stage.path().exists());
        assert!(!stage.journal_path().exists());
        fs::remove_dir(root.join("journal")).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn rejects_replaced_stage_and_leaves_all_files() {
        let root = std::env::temp_dir().join(format!("jxl-iff-cleanup-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        let cancel = AtomicBool::new(false);
        stage.write_bounded(b"encoded", 32, &cancel).unwrap();
        let expected = stage
            .capture_after_encoding(&cancel)
            .unwrap()
            .identity()
            .clone();
        fs::rename(stage.path(), root.join("original")).unwrap();
        fs::write(stage.path(), b"other").unwrap();
        assert!(candidate(&stage, &expected).is_err());
        assert_eq!(fs::read(stage.path()).unwrap(), b"other");
        assert!(stage.journal_path().exists());
        fs::remove_file(stage.path()).unwrap();
        fs::remove_file(root.join("original")).unwrap();
        fs::remove_file(stage.journal_path()).unwrap();
        fs::remove_dir(root.join("journal")).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn rejects_modified_ownership_record_without_deleting_candidate() {
        let root = std::env::temp_dir().join(format!("jxl-iff-cleanup-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        let cancel = AtomicBool::new(false);
        stage.write_bounded(b"encoded", 32, &cancel).unwrap();
        let expected = stage
            .capture_after_encoding(&cancel)
            .unwrap()
            .identity()
            .clone();
        fs::write(stage.journal_path(), b"tampered").unwrap();
        assert!(candidate(&stage, &expected).is_err());
        assert_eq!(fs::read(stage.path()).unwrap(), b"encoded");
        assert_eq!(fs::read(stage.journal_path()).unwrap(), b"tampered");
        fs::remove_file(stage.path()).unwrap();
        fs::remove_file(stage.journal_path()).unwrap();
        fs::remove_dir(root.join("journal")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
