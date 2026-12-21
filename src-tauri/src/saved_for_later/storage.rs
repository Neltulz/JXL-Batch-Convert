//! Atomic user-bound storage. A renderer never supplies a location or a manifest.
use super::Entry;
use crate::output_commit::journal_io::LockedDirectory;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

const LIMIT: u64 = 64 * 1024 * 1024;
const CONTEXT: &[u8] = b"JXL Batch Convert / saved for later / v1";
pub(super) const DIRECTORY: &str = "saved-for-later-v1";

pub(super) struct Store {
    path: PathBuf,
    _directory: LockedDirectory,
    _lock: File,
    pub entries: Vec<Entry>,
}

pub(super) fn read_bounded(dir: &LockedDirectory, path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    dir.read_locked(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("Record too large"));
    }
    Ok(bytes)
}

impl Store {
    pub fn open(root: &Path) -> io::Result<Self> {
        let _parent = LockedDirectory::open(root)?;
        let path = root.join(DIRECTORY);
        match fs::create_dir(&path) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let dir = LockedDirectory::open(&path)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path.join("queue.lock"))?;
        crate::input_validation::check_path_components(&path.join("queue.lock"))?;
        lock.lock()?;
        let entries: Vec<Entry> = match read_bounded(&dir, &path.join("entries")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
            result => {
                let bytes = crate::user_protection::transform(result?, false, CONTEXT.to_vec())?;
                serde_json::from_slice(&bytes).map_err(io::Error::other)?
            }
        };
        if entries.len() > 10_000 {
            return Err(io::Error::other("Saved queue too large"));
        }
        Ok(Self {
            path,
            _directory: dir,
            _lock: lock,
            entries,
        })
    }

    pub fn commit(&self) -> Result<(), String> {
        if self.entries.len() > 10_000 {
            return Err(
                "Saved for later is limited to 10,000 files. Restore or forget some files first."
                    .into(),
            );
        }
        self.write()
            .map_err(|_| "Could not update Saved for later. The previous list was kept.".into())
    }

    fn write(&self) -> io::Result<()> {
        let bytes = serde_json::to_vec(&self.entries).map_err(io::Error::other)?;
        let sealed = crate::user_protection::transform(bytes, true, CONTEXT.to_vec())?;
        if sealed.len() as u64 > LIMIT {
            return Err(io::Error::other("Saved queue exceeds size limit"));
        }
        let mut temp = tempfile::NamedTempFile::new_in(&self.path)?;
        temp.write_all(&sealed)?;
        temp.as_file().sync_all()?;
        temp.persist(self.path.join("entries"))
            .map_err(|e| e.error)?;
        Ok(())
    }
}
