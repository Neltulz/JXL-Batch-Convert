//! Cross-process admission for private IFF preview cache writes. This bounds
//! cooperating app writers, not changes made by unrelated processes. No
//! existing file is removed or adopted as owned.
use crate::output_commit::journal_io::LockedDirectory;
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

pub const CACHE_LIMIT: u64 = 512 * 1024 * 1024;
pub const RESERVATION: u64 = 82 * 1024 * 1024;
const MAX_ENTRIES: usize = 20_000;
const MAX_DEPTH: usize = 16;
const REPARSE: u32 = 0x400;

pub struct Admission {
    _parent: LockedDirectory,
    _directory: LockedDirectory,
    _lock: File,
    path: PathBuf,
}
impl Admission {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn total_once(root: &Path) -> io::Result<u64> {
    let mut pending = vec![(root.to_owned(), 0usize)];
    let mut sum = 0u64;
    let mut seen = 0usize;
    while let Some((directory, depth)) = pending.pop() {
        if depth > MAX_DEPTH {
            return Err(io::Error::other("Preview cache directory depth exceeded"));
        }
        let _guard = LockedDirectory::open(&directory)?;
        for entry in fs::read_dir(directory)? {
            seen += 1;
            if seen > MAX_ENTRIES {
                return Err(io::Error::other("Preview cache entry limit exceeded"));
            }
            let entry = entry?;
            let metadata = fs::symlink_metadata(entry.path())?;
            if metadata.file_attributes() & REPARSE != 0 || metadata.file_type().is_symlink() {
                return Err(io::Error::other("Preview cache contains a reparse point"));
            }
            if metadata.is_dir() {
                pending.push((entry.path(), depth + 1));
            } else if metadata.is_file() {
                sum = sum
                    .checked_add(metadata.len())
                    .ok_or_else(|| io::Error::other("Preview cache size overflow"))?;
            } else {
                return Err(io::Error::other(
                    "Preview cache contains an unsupported entry",
                ));
            }
            if sum > CACHE_LIMIT {
                return Err(io::Error::other("Preview cache exceeds quota"));
            }
        }
    }
    Ok(sum)
}

// Other batch workers may publish and remove their own staging files while
// this directory is being enumerated. Restart the complete scan rather than
// ignoring a vanished entry, which could undercount the cache.
fn retry_disappeared(mut scan: impl FnMut() -> io::Result<u64>) -> io::Result<u64> {
    for attempt in 0..40 {
        match scan() {
            Err(error) if error.kind() == io::ErrorKind::NotFound && attempt < 39 => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            result => return result,
        }
    }
    unreachable!()
}

/// Hold this admission until all writers have exited. Failed stages count
/// toward later admissions and are never automatically deleted.
pub fn acquire(root: &Path) -> io::Result<Admission> {
    let parent = LockedDirectory::open(root)?;
    let path = root.join(".jxl-preview-cache");
    let created = match fs::create_dir(&path) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
        Err(e) => return Err(e),
    };
    // The trusted parent and the direct child stay identity-pinned for the
    // entire admission. Reparse points are rejected by LockedDirectory.
    let directory = LockedDirectory::open(&path)?;
    if created {
        crate::batch_staging::track_directory(&path, &directory)?;
    }
    let lock_path: PathBuf = path.join(".iff-preview.lock");
    let lock = match OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&lock_path)
    {
        Ok(file) => {
            let identity = crate::source_identity::fingerprint(&file, &std::sync::atomic::AtomicBool::new(false))?;
            crate::batch_staging::track_file(&lock_path, &identity)?;
            file
        },
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => OpenOptions::new()
            .read(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&lock_path)?,
        Err(e) => return Err(e),
    };
    let info = lock.metadata()?;
    if !info.is_file() || info.file_attributes() & REPARSE != 0 {
        return Err(io::Error::other("Invalid preview cache lock"));
    }
    let bytes = retry_disappeared(|| total_once(&path))?;
    if bytes > CACHE_LIMIT - RESERVATION {
        return Err(io::Error::other(
            "Preview cache quota is full; review retained stages",
        ));
    }
    Ok(Admission {
        _parent: parent,
        _directory: directory,
        _lock: lock,
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retries_complete_scan_for_disappeared_entries_and_never_ignores_other_errors() {
        let mut calls = 0;
        let bytes = retry_disappeared(|| {
            calls += 1;
            if calls < 3 {
                Err(io::ErrorKind::NotFound.into())
            } else {
                Ok(42)
            }
        })
        .unwrap();
        assert_eq!((calls, bytes), (3, 42));
        let mut calls = 0;
        let error = retry_disappeared(|| {
            calls += 1;
            Err(io::ErrorKind::PermissionDenied.into())
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(calls, 1);
    }
    #[test]
    fn serializes_cache_writers_and_rejects_full_cache_without_deleting_data() {
        let root = std::env::temp_dir().join(format!("jxl-iff-quota-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let unrelated = root.join("other-batch-stage.bin");
        let unrelated_file = File::create(&unrelated).unwrap();
        unrelated_file.set_len(CACHE_LIMIT + 1).unwrap();
        drop(unrelated_file);
        let first = acquire(&root).unwrap();
        assert!(acquire(&root).is_err());
        drop(first);
        let foreign = root.join(".jxl-preview-cache/retained.bin");
        let file = File::create(&foreign).unwrap();
        file.set_len(CACHE_LIMIT - RESERVATION + 1).unwrap();
        drop(file);
        assert!(acquire(&root).is_err());
        assert_eq!(
            fs::metadata(&foreign).unwrap().len(),
            CACHE_LIMIT - RESERVATION + 1
        );
        fs::remove_file(foreign).unwrap();
        fs::remove_file(root.join(".jxl-preview-cache/.iff-preview.lock")).unwrap();
        fs::remove_dir(root.join(".jxl-preview-cache")).unwrap();
        assert_eq!(fs::metadata(&unrelated).unwrap().len(), CACHE_LIMIT + 1);
        fs::remove_file(unrelated).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn rejects_junction_without_touching_its_target() {
        let root =
            std::env::temp_dir().join(format!("jxl-iff-quota-junction-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let cache = root.join("cache");
        let outside = root.join("outside");
        fs::create_dir(&cache).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("sentinel"), b"keep").unwrap();
        let owned = cache.join(".jxl-preview-cache");
        fs::create_dir(&owned).unwrap();
        let junction = owned.join("redirect");
        assert!(std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(&outside)
            .status()
            .unwrap()
            .success());
        assert!(acquire(&cache).is_err());
        assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"keep");
        fs::remove_dir(junction).unwrap();
        fs::remove_file(owned.join(".iff-preview.lock")).unwrap();
        fs::remove_dir(owned).unwrap();
        fs::remove_dir(cache).unwrap();
        fs::remove_file(outside.join("sentinel")).unwrap();
        fs::remove_dir(outside).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn rejects_replaced_cache_directory_without_touching_target() {
        let root = std::env::temp_dir().join(format!("jxl-cache-child-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let outside = root.join("outside");
        let scratch = root.join("scratch");
        fs::create_dir(&outside).unwrap();
        fs::create_dir(&scratch).unwrap();
        fs::write(outside.join("sentinel"), b"keep").unwrap();
        let link = scratch.join(".jxl-preview-cache");
        assert!(std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .status()
            .unwrap()
            .success());
        assert!(acquire(&scratch).is_err());
        assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"keep");
        fs::remove_dir(link).unwrap();
        fs::remove_dir(scratch).unwrap();
        fs::remove_file(outside.join("sentinel")).unwrap();
        fs::remove_dir(outside).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
