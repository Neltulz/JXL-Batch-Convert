//! A batch holds its source-drive scratch directory until publication finishes.
//! No source data is opened or copied. Cleanup never walks directory contents.
use super::{drive_root, invalid, LockedDirectory};
use crate::source_identity::{fingerprint, SourceIdentity};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    mem::{size_of, zeroed},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
};
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle,
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_GENERIC_READ, FILE_READ_ATTRIBUTES,
};

struct Folder {
    path: PathBuf,
    guard: Option<LockedDirectory>,
    owned: bool,
}

impl Folder {
    fn open(path: PathBuf, reuse: bool) -> io::Result<Self> {
        let owned = match fs::create_dir(&path) {
            Ok(()) => true,
            // The stable root is explicitly designated for this app. Remove
            // it after use only if it is still the checked directory and empty.
            Err(error) if reuse && error.kind() == io::ErrorKind::AlreadyExists => true,
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "Cannot create JXL staging folder {}: {error}",
                        path.display()
                    ),
                ))
            }
        };
        let guard = LockedDirectory::open(&path)?;
        Ok(Self {
            path,
            guard: Some(guard),
            owned,
        })
    }

    fn identity(&self) -> &(String, String) {
        self.guard
            .as_ref()
            .expect("guard held until drop")
            .identity()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if !self.owned {
            return;
        }
        let expected = self.identity().clone();
        drop(self.guard.take());
        // Reopen with DELETE access after releasing the deny-delete lock.
        // A replacement, open handle, or nonempty directory causes retention.
        let _ = remove_owned(&self.path, &Entry::Directory(expected));
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) enum Entry {
    Directory((String, String)),
    File(SourceIdentity),
    /// A decoder-created file whose contents are still being written.
    MutableFile((String, String)),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ScratchRecord {
    pub version: u8,
    pub pid: u32,
    pub batch: PathBuf,
    pub path: PathBuf,
    pub entry: Entry,
}

pub(super) fn remove_owned(path: &Path, entry: &Entry) -> io::Result<()> {
    let _parent = LockedDirectory::open(
        path.parent()
            .ok_or_else(|| invalid("Missing staging parent"))?,
    )?;
    let file = OpenOptions::new()
        .access_mode(
            DELETE
                | match entry {
                    Entry::Directory(_) => FILE_READ_ATTRIBUTES,
                    Entry::File(_) | Entry::MutableFile(_) => FILE_GENERIC_READ,
                },
        )
        .share_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let inode = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    let attributes =
        info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT);
    let matches = match entry {
        Entry::Directory(expected) => {
            attributes == FILE_ATTRIBUTE_DIRECTORY
                && info.dwVolumeSerialNumber.to_string() == expected.0
                && inode.to_string() == expected.1
        }
        Entry::File(expected) => {
            attributes == 0
                && info.nNumberOfLinks == 1
                && fingerprint(&file, &std::sync::atomic::AtomicBool::new(false))? == *expected
        }
        Entry::MutableFile(expected) => {
            attributes == 0
                && info.nNumberOfLinks == 1
                && info.dwVolumeSerialNumber.to_string() == expected.0
                && inode.to_string() == expected.1
        }
    };
    if !matches {
        return Err(invalid("Staging entry changed; retained"));
    }
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileDispositionInfo,
            &disposition as *const _ as _,
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Remove only the checked directory itself, and only if it is empty.
pub(super) fn remove_empty_directory(path: &Path) -> io::Result<()> {
    let guard = LockedDirectory::open(path)?;
    let identity = guard.identity().clone();
    drop(guard);
    remove_owned(path, &Entry::Directory(identity))
}

// Keep the creating batch's ownership alive if another batch shares the root.
static ROOTS: LazyLock<Mutex<HashMap<PathBuf, Weak<Folder>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) struct DriveStageBatch {
    // Drop in this order so the child is gone before the shared root is released.
    batch: Folder,
    _root: Arc<Folder>,
    scratch: Vec<(PathBuf, Entry)>,
    scratch_records: Vec<(PathBuf, PathBuf, SourceIdentity)>,
    unpublished: Vec<super::unpublished::Unpublished>,
}

impl Drop for DriveStageBatch {
    fn drop(&mut self) {
        // Only explicitly registered creations, in reverse creation order.
        // Never enumerate the directory or remove unrelated entries.
        for file in &self.unpublished {
            file.cleanup();
        }
        let cancel = std::sync::atomic::AtomicBool::new(false);
        for (path, entry) in self.scratch.iter().rev() {
            if let Err(error) = crate::retry::retry_locked(&cancel, || remove_owned(path, entry)) {
                if error.kind() != io::ErrorKind::NotFound {
                    eprintln!(
                        "[JXL] Could not clean a staging intermediate at {}: {error}",
                        path.display()
                    );
                }
            }
        }
        for (scratch_path, record_path, identity) in &self.scratch_records {
            if matches!(scratch_path.try_exists(), Ok(false)) {
                let _ = remove_owned(record_path, &Entry::File(identity.clone()));
            }
        }
    }
}

impl DriveStageBatch {
    pub(crate) fn create(source: &Path) -> io::Result<Self> {
        let drive = drive_root(source)?;
        let input = LockedDirectory::open(
            source
                .parent()
                .ok_or_else(|| invalid("Missing source directory"))?,
        )?;
        let guard = LockedDirectory::open(&drive)?;
        if input.identity().0 != guard.identity().0 {
            return Err(invalid("Source is not on its drive's root volume"));
        }
        Self::under(&drive)
    }

    fn under(drive: &Path) -> io::Result<Self> {
        let path = drive.join("_JXLBC_Temp");
        let root = {
            let mut roots = ROOTS
                .lock()
                .map_err(|_| io::Error::other("Staging lock unavailable"))?;
            roots.retain(|_, value| value.strong_count() != 0);
            if let Some(root) = roots.get(&path).and_then(Weak::upgrade) {
                root
            } else {
                let root = Arc::new(Folder::open(path.clone(), true)?);
                roots.insert(path, Arc::downgrade(&root));
                root
            }
        };
        let batch = Folder::open(
            root.path.join(format!("batch-{}", uuid::Uuid::new_v4())),
            false,
        )?;
        Ok(Self {
            batch,
            _root: root,
            scratch: Vec::new(),
            scratch_records: Vec::new(),
            unpublished: Vec::new(),
        })
    }

    pub(crate) fn track_jxl(&mut self, stage: &mut super::StagedOutput) {
        self.unpublished
            .push(super::unpublished::Unpublished::register(stage));
    }

    fn track(&mut self, path: &Path, entry: Entry) -> io::Result<()> {
        let relative = path
            .strip_prefix(self.path())
            .map_err(|_| invalid("Scratch path outside batch"))?;
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Err(invalid("Invalid scratch entry"));
        }
        self.scratch.push((path.to_owned(), entry));
        Ok(())
    }

    pub(crate) fn track_directory(
        &mut self,
        path: &Path,
        identity: &(String, String),
    ) -> io::Result<()> {
        self.track(path, Entry::Directory(identity.clone()))
    }

    pub(crate) fn track_file(&mut self, path: &Path, identity: &SourceIdentity) -> io::Result<()> {
        self.track(path, Entry::File(identity.clone()))
    }

    pub(crate) fn track_mutable_file(
        &mut self,
        path: &Path,
        identity: &SourceIdentity,
    ) -> io::Result<()> {
        if identity.device.is_empty()
            || identity.device == "0"
            || identity.inode.is_empty()
            || identity.inode == "0"
        {
            return Err(invalid("Intermediate file identity is unavailable"));
        }
        self.track(
            path,
            Entry::MutableFile((identity.device.clone(), identity.inode.clone())),
        )
    }

    pub(crate) fn track_intermediate_record(
        &mut self,
        stage: &super::StagedOutput,
    ) -> io::Result<()> {
        let relative = stage
            .path()
            .strip_prefix(self.path())
            .map_err(|_| invalid("Intermediate outside batch"))?;
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return Err(invalid("Invalid intermediate path"));
        }
        self.scratch_records.push((
            stage.path().to_owned(),
            stage.journal_path().to_owned(),
            stage.journal_record_identity().clone(),
        ));
        Ok(())
    }

    fn persist(&mut self, journal: &Path, path: &Path, entry: Entry) -> io::Result<()> {
        let record = ScratchRecord {
            version: 1,
            pid: std::process::id(),
            batch: self.path().to_owned(),
            path: path.to_owned(),
            entry,
        };
        let bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
        let parent = journal
            .parent()
            .ok_or_else(|| invalid("Missing journal parent"))?;
        let _parent_guard = LockedDirectory::open(parent)?;
        match fs::create_dir(journal) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error),
        }
        let directory = LockedDirectory::open(journal)?;
        let record_path = journal.join(format!("{}.scratch.json", uuid::Uuid::new_v4()));
        let mut file = directory.create_new(&record_path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        let identity = fingerprint(&file, &std::sync::atomic::AtomicBool::new(false))?;
        self.scratch_records
            .push((path.to_owned(), record_path, identity));
        Ok(())
    }

    pub(crate) fn persist_directory(
        &mut self,
        journal: &Path,
        path: &Path,
        identity: &(String, String),
    ) -> io::Result<()> {
        self.persist(journal, path, Entry::Directory(identity.clone()))
    }

    pub(crate) fn persist_file(
        &mut self,
        journal: &Path,
        path: &Path,
        identity: &SourceIdentity,
    ) -> io::Result<()> {
        self.persist(journal, path, Entry::File(identity.clone()))
    }

    pub(crate) fn persist_mutable_file(
        &mut self,
        journal: &Path,
        path: &Path,
        identity: &SourceIdentity,
    ) -> io::Result<()> {
        self.persist(
            journal,
            path,
            Entry::MutableFile((identity.device.clone(), identity.inode.clone())),
        )
    }

    pub(crate) fn path(&self) -> &Path {
        &self.batch.path
    }

    pub(super) fn directory_identity(&self) -> &(String, String) {
        self.batch.identity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{output_publish::publish_no_clobber, output_transaction::valid_stage_location};
    use std::sync::atomic::AtomicBool;

    fn fixture() -> PathBuf {
        let path = std::env::temp_dir().join(format!("jxl-drive-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn drained_batch_removes_partial_and_cancelled_outputs_but_preserves_uncertainty() {
        for case in ["partial", "cancelled", "changed", "interrupted", "alias"] {
            let drive = fixture();
            let mut batch = DriveStageBatch::under(&drive).unwrap();
            let mut stage = batch.create_stage(&drive, &drive.join("journal")).unwrap();
            batch.track_jxl(&mut stage);
            let cancel = AtomicBool::new(false);
            stage.write_bounded(b"encoded", 100, &cancel).unwrap();
            let path = stage.path().to_owned();
            let journal = stage.journal_path().to_owned();
            let batch_dir = batch.path().to_owned();
            if case != "partial" {
                let verified = stage.capture_after_encoding(&cancel).unwrap();
                stage.remember_verified(verified.identity());
            }
            match case {
                "changed" => fs::write(&path, b"changed").unwrap(),
                "interrupted" => stage.hand_off_to_recovery(),
                "alias" => fs::hard_link(&path, drive.join("alias")).unwrap(),
                _ => (),
            }
            drop(stage);
            assert!(path.exists(), "cleanup must wait for worker drain");
            drop(batch);
            let retained = matches!(case, "changed" | "interrupted" | "alias");
            assert_eq!(path.exists(), retained, "{case}");
            assert_eq!(journal.exists(), retained, "{case}");
            assert_eq!(batch_dir.exists(), retained, "{case}");
            fs::remove_dir_all(drive).unwrap();
        }
    }

    #[test]
    fn scratch_cleanup_checks_file_identity_and_never_adopts_unregistered_entries() {
        let drive = fixture();
        let mut batch = DriveStageBatch::under(&drive).unwrap();
        let scratch = batch.path().join("decoder");
        fs::create_dir(&scratch).unwrap();
        let directory = LockedDirectory::open(&scratch).unwrap();
        batch
            .track_directory(&scratch, directory.identity())
            .unwrap();
        let cancel = AtomicBool::new(false);
        for name in ["owned", "changed", "alias"] {
            let path = scratch.join(name);
            fs::write(&path, b"generated").unwrap();
            let identity = crate::source_identity::SourceSnapshot::capture(&path, &cancel)
                .unwrap()
                .identity;
            batch.track_file(&path, &identity).unwrap();
            assert!(batch
                .track_file(&drive.join("source.png"), &identity)
                .is_err());
        }
        fs::write(scratch.join("changed"), b"new content").unwrap();
        fs::hard_link(scratch.join("alias"), drive.join("outside")).unwrap();
        fs::write(scratch.join("unknown"), b"unrelated").unwrap();
        drop(directory);
        drop(batch);
        assert!(!scratch.join("owned").exists());
        assert_eq!(fs::read(scratch.join("changed")).unwrap(), b"new content");
        assert!(scratch.join("alias").exists());
        assert_eq!(fs::read(scratch.join("unknown")).unwrap(), b"unrelated");
        fs::remove_dir_all(drive).unwrap();
    }

    #[test]
    fn only_local_source_drive_batch_names_are_valid() {
        let source = Path::new(r"\\?\e:\photos\original.png");
        assert_eq!(drive_root(source).unwrap(), Path::new(r"E:\"));
        for bad in [r"\\server\share\a.png", r"E:a.png", r"E:\..\a.png"] {
            assert!(drive_root(Path::new(bad)).is_err());
        }
        let stage = PathBuf::from(format!(
            r"E:\_JXLBC_Temp\batch-{}\.jxl-{}.tmp.jxl",
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4()
        ));
        let output = Path::new(r"E:\photos\output.jxl");
        assert!(valid_stage_location(source, &stage, output));
        assert!(!valid_stage_location(
            source,
            &stage,
            Path::new(r"F:\output.jxl")
        ));
        let transferred = PathBuf::from(format!(
            r"F:\_JXLBC_Temp\batch-{}\.jxl-{}.tmp.jxl",
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4()
        ));
        assert!(valid_stage_location(source, &transferred, Path::new(r"F:\output.jxl")));
        assert!(!valid_stage_location(
            source,
            &stage.with_file_name("other.jxl"),
            output
        ));
        assert!(!valid_stage_location(
            source,
            &Path::new(r"E:\other").join(stage.file_name().unwrap()),
            output
        ));
    }

    #[test]
    fn publishes_only_to_bound_folder_and_cleans_empty_shared_root() {
        let drive = fixture();
        let first = DriveStageBatch::under(&drive).unwrap();
        let second = DriveStageBatch::under(&drive).unwrap();
        let root = drive.join("_JXLBC_Temp");
        assert_ne!(first.path(), second.path());
        assert_eq!(first.path().parent(), Some(root.as_path()));
        let original = drive.join("original.png");
        fs::write(&original, b"original bytes").unwrap();
        let stage = first.create_stage(&drive, &drive.join("journal")).unwrap();
        assert_eq!(stage.path().parent(), Some(first.path()));
        assert_eq!(fs::read_dir(first.path()).unwrap().count(), 1);
        assert_eq!(fs::metadata(stage.path()).unwrap().len(), 0);
        let cancel = AtomicBool::new(false);
        stage.write_bounded(b"encoded bytes", 100, &cancel).unwrap();
        let identity = stage
            .capture_after_encoding(&cancel)
            .unwrap()
            .identity()
            .clone();
        let publish = |path: &Path| publish_no_clobber(&stage, &identity, path, &cancel);
        assert!(publish(&second.path().join("wrong.jxl")).is_err());
        let destination = drive.join("converted.jxl");
        fs::write(&destination, b"existing").unwrap();
        assert!(publish(&destination).is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"existing");
        let alternate = drive.join("alternate.jxl");
        publish(&alternate).unwrap();
        assert_eq!(fs::read(alternate).unwrap(), b"encoded bytes");
        assert_eq!(fs::read(original).unwrap(), b"original bytes");
        let first_path = first.path().to_owned();
        drop(first);
        assert!(!first_path.exists());
        assert!(second.path().exists());
        drop(second);
        assert!(!root.exists());
        fs::remove_dir_all(drive).unwrap();
    }

    #[test]
    fn removes_empty_existing_root_but_retains_unknown_files_and_rejects_replaced_destination() {
        let drive = fixture();
        let root = drive.join("_JXLBC_Temp");
        fs::create_dir(&root).unwrap();
        drop(DriveStageBatch::under(&drive).unwrap());
        assert!(!root.exists());
        let batch = DriveStageBatch::under(&drive).unwrap();
        let destination = drive.join("output");
        fs::create_dir(&destination).unwrap();
        let stage = batch
            .create_stage(&destination, &drive.join("journal"))
            .unwrap();
        fs::rename(&destination, drive.join("saved")).unwrap();
        fs::create_dir(&destination).unwrap();
        assert!(stage
            .lock_publication_directories(&destination, ".jxl")
            .is_err());
        let unknown = batch.path().join("unknown.bin");
        fs::write(&unknown, b"retain").unwrap();
        drop(batch);
        assert_eq!(fs::read(unknown).unwrap(), b"retain");
        assert!(stage.path().exists());
        fs::remove_dir_all(drive).unwrap();
    }
}
