//! Source fingerprinting only. Callers must not treat a fingerprint as permission
//! to remove a file; verified-output and guarded original handling are separate.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceIdentity {
    pub device: String,
    pub inode: String,
    pub size: u64,
    pub modified: String,
    pub changed: String,
    pub sha256: String,
}

pub fn same_identity(a: &SourceIdentity, b: &SourceIdentity) -> bool {
    a == b
}
pub fn same_verified_output(a: &SourceIdentity, b: &SourceIdentity) -> bool {
    a.device == b.device
        && a.inode == b.inode
        && a.size == b.size
        && a.modified == b.modified
        && a.sha256 == b.sha256
}

/// A changed Windows bookkeeping timestamp can be rechecked by a new move
/// attempt. A changed file ID, content, size or mtime is never transient.
pub(crate) fn identity_mismatch(expected: &SourceIdentity, actual: &SourceIdentity, label: &'static str) -> io::Error {
    let kind = if expected != actual && same_verified_output(expected, actual) {
        io::ErrorKind::WouldBlock
    } else {
        io::ErrorKind::InvalidData
    };
    io::Error::new(kind, label)
}

#[derive(Debug, PartialEq, Eq)]
struct Attributes {
    device: u64,
    inode: u64,
    size: u64,
    modified: i128,
    changed: i128,
}

fn cancelled(flag: &AtomicBool) -> io::Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Source identity check cancelled",
        ))
    } else {
        Ok(())
    }
}
fn uncertain(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(windows)]
fn attributes(file: &File) -> io::Result<Attributes> {
    windows_attributes(file, false)
}

#[cfg(windows)]
fn windows_attributes(file: &File, catalog_only: bool) -> io::Result<Attributes> {
    use std::{
        mem::{size_of, zeroed},
        os::windows::io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_BASIC_INFO,
    };
    let handle = file.as_raw_handle() as _;
    // Both queries operate on the open handle, never a potentially replaced path.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut basic: FILE_BASIC_INFO = unsafe { zeroed() };
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileBasicInfo,
            &mut basic as *mut _ as _,
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if catalog_only {
        crate::windows_cloud::validate_catalog_file(file, info.dwFileAttributes)?;
    } else {
        crate::windows_cloud::validate(file, info.dwFileAttributes)?;
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        return Err(uncertain("Source is not a regular file"));
    }
    let inode = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if inode == 0 {
        return Err(uncertain("Source file identity is unavailable"));
    }
    // Windows FILETIME is in 100 ns ticks since 1601; Electron stores Unix ns.
    const UNIX_EPOCH_TICKS: i128 = 116_444_736_000_000_000;
    let unix_ns = |ticks: i64| (i128::from(ticks) - UNIX_EPOCH_TICKS) * 100;
    Ok(Attributes {
        device: u64::from(info.dwVolumeSerialNumber),
        inode,
        size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
        modified: unix_ns(basic.LastWriteTime),
        changed: unix_ns(basic.ChangeTime),
    })
}

#[cfg(unix)]
fn attributes(file: &File) -> io::Result<Attributes> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    if !m.is_file() || m.ino() == 0 {
        return Err(uncertain("Source is not a regular identifiable file"));
    }
    Ok(Attributes {
        device: m.dev(),
        inode: m.ino(),
        size: m.size(),
        modified: i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec()),
        changed: i128::from(m.ctime()) * 1_000_000_000 + i128::from(m.ctime_nsec()),
    })
}

#[cfg(windows)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_read(buffer, offset)
}
#[cfg(unix)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    file.read_at(buffer, offset)
}

pub fn fingerprint(file: &File, cancel: &AtomicBool) -> io::Result<SourceIdentity> {
    let mut buffer = vec![0_u8; 256 * 1024];
    for attempt in 0..3 {
        cancelled(cancel)?;
        let before = attributes(file)?;
        let mut hash = Sha256::new();
        let mut offset = 0_u64;
        loop {
            cancelled(cancel)?;
            let count = read_at(file, &mut buffer, offset)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
            offset = offset
                .checked_add(count as u64)
                .ok_or_else(|| uncertain("Source is too large"))?;
        }
        let after = attributes(file)?;
        if before == after && offset == after.size {
            return Ok(SourceIdentity {
                device: after.device.to_string(),
                inode: after.inode.to_string(),
                size: after.size,
                modified: after.modified.to_string(),
                changed: after.changed.to_string(),
                sha256: format!("{:x}", hash.finalize()),
            });
        }
        if attempt < 2 {
            for _ in 0..(10 * (attempt + 1)) {
                cancelled(cancel)?;
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
    Err(uncertain(
        "File changed while its identity was being checked after 3 attempts",
    ))
}

#[cfg(windows)]
fn normalize(path: &Path) -> String {
    let path = path.to_string_lossy().replace('/', "\\");
    let path = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
    };
    path.to_lowercase()
}
#[cfg(unix)]
fn normalize(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(windows)]
fn actual_handle_path(handle: &File) -> io::Result<PathBuf> {
    use std::{
        ffi::OsString,
        os::windows::{ffi::OsStringExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
    let mut buffer = vec![0_u16; 32_768];
    let count = unsafe {
        GetFinalPathNameByHandleW(
            handle.as_raw_handle() as _,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            0,
        )
    };
    if count == 0 {
        return Err(io::Error::last_os_error());
    }
    if count as usize >= buffer.len() {
        return Err(uncertain("Resolved source path is too long"));
    }
    buffer.truncate(count as usize);
    Ok(PathBuf::from(OsString::from_wide(&buffer)))
}

/// Read-only Windows file identity key for catalog alias discovery. This does
/// not hash content and is never evidence authorizing a source action.
#[cfg(windows)]
pub(crate) fn catalog_identity_key(path: &Path) -> io::Result<(String, String)> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES};
    let absolute = std::path::absolute(path)?;
    if absolute.to_str().is_none() {
        return Err(uncertain("Catalog path is not Unicode"));
    }
    if fs::symlink_metadata(&absolute)?.file_type().is_symlink()
        || normalize(&fs::canonicalize(&absolute)?) != normalize(&absolute)
    {
        return Err(uncertain("Catalog path is ambiguous"));
    }
    let file = OpenOptions::new()
        .read(true)
        // Alias discovery needs only the file ID and attributes. Requesting
        // data-read access here lets an unrelated catalog file's sharing mode
        // block every completed original from moving.
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&absolute)?;
    let final_path = actual_handle_path(&file)?;
    if final_path.to_str().is_none() || normalize(&final_path) != normalize(&absolute) {
        return Err(uncertain("Catalog handle path changed"));
    }
    let info = windows_attributes(&file, true)?;
    if info.device == 0 || info.inode == 0 {
        return Err(uncertain("Catalog file identity unavailable"));
    }
    Ok((info.device.to_string(), info.inode.to_string()))
}

/// Only initial batch preparation may request data for an authorized input.
/// Never hydrate during ordinary capture, recovery, or original-file actions.
#[cfg(windows)]
pub(crate) fn prepare_authorized_input(
    path: &Path,
    cancel: &AtomicBool,
    minimum_mib: u64,
    timeout: Duration,
) -> io::Result<()> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ,
    };
    cancelled(cancel)?;
    let parent = path.parent().ok_or_else(|| uncertain("Missing source parent"))?;
    let _directory = crate::output_commit::journal_io::LockedDirectory::open(parent)?;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(uncertain("Source is not a regular file"));
    }
    if crate::windows_cloud::needs_data(metadata.file_attributes()) {
        if !crate::input_validation::is_supported(path)
            || path.file_name().and_then(|name| name.to_str()).is_none_or(|name| name.contains(':'))
        {
            return Err(uncertain("Invalid cloud image path"));
        }
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OVERLAPPED)
            .open(path)?;
        let resolved = actual_handle_path(&file)?;
        if resolved.to_str().is_none() || path.to_str().is_none() || normalize(&resolved) != normalize(path) {
            return Err(uncertain("Cloud input path changed"));
        }
        let before = windows_attributes(&file, true)?;
        cancelled(cancel)?;
        let file = crate::windows_cloud::hydrate(
            file, cancel, parent, before.device, before.size, minimum_mib, timeout,
        )?;
        let after = attributes(&file)?;
        if (before.device, before.inode, before.size, before.modified)
            != (after.device, after.inode, after.size, after.modified)
        {
            return Err(uncertain("Cloud input changed during download"));
        }
    }
    // The provider can update ChangeTime. Bind the first fingerprint only
    // after hydration has completed and initial sync metadata has settled.
    crate::windows_cloud::settle_new_input(path, cancel)
}

pub struct SourceSnapshot {
    path: PathBuf,
    pub identity: SourceIdentity,
    handle: File,
}
/// Holds the file and every ancestor against ordinary Windows write, delete and
/// rename opens while a child reads it. Existing writable memory mappings can
/// outlive their creating handle and are not excluded by sharing flags. This
/// guard therefore does not authorize publishing or changing an original.
#[cfg(windows)]
pub(crate) struct ReadPin {
    _directory: crate::output_commit::journal_io::LockedDirectory,
    file: File,
    identity: SourceIdentity,
}
#[cfg(windows)]
impl ReadPin {
    /// The saved identity is only an expectation. Lock every path component
    /// before reading a byte, then compare the fingerprint of the pinned file.
    #[cfg(feature = "experimental-batch")]
    pub(crate) fn open_expected(
        path: &Path,
        expected: &SourceIdentity,
        cancel: &AtomicBool,
    ) -> io::Result<Self> {
        let pin = Self::capture_current(path, cancel)?;
        if pin.identity != *expected {
            return Err(identity_mismatch(expected, &pin.identity, "Pinned input changed"));
        }
        Ok(pin)
    }

    #[cfg(feature = "experimental-batch")]
    pub(crate) fn capture_current(path: &Path, cancel: &AtomicBool) -> io::Result<Self> {
        let parent = path.parent().ok_or_else(|| uncertain("Input has no parent"))?;
        let directory = crate::output_commit::journal_io::LockedDirectory::open(parent)?;
        let file = directory.read_locked(path)?;
        let identity = fingerprint(&file, cancel)?;
        Ok(Self { _directory: directory, file, identity })
    }

    #[cfg(feature = "experimental-batch")]
    pub(crate) fn identity(&self) -> &SourceIdentity {
        &self.identity
    }

    pub fn assert_unchanged(&self, cancel: &AtomicBool) -> io::Result<()> {
        let current = fingerprint(&self.file, cancel)?;
        if current != self.identity {
            return Err(identity_mismatch(&self.identity, &current, "Pinned input changed"));
        }
        Ok(())
    }

}
impl SourceSnapshot {
    /// Check an app-owned stage or published output; never use this to identify
    /// an original or as authority to alter one.
    pub(crate) fn assert_output_unchanged(&self, cancel: &AtomicBool) -> io::Result<()> {
        if !same_verified_output(&fingerprint(&self.handle, cancel)?, &self.identity) {
            return Err(uncertain("Staged output changed during conversion"));
        }
        let current = Self::capture_output(&self.path, cancel)?;
        if !same_verified_output(&current.identity, &self.identity) {
            return Err(uncertain("Staged output was replaced during conversion"));
        }
        Ok(())
    }
    #[cfg(windows)]
    pub(crate) fn pin_read_only(&self, cancel: &AtomicBool) -> io::Result<ReadPin> {
        self.pin_read_only_inner(cancel, false)
    }
    /// A published JXL remains the same verified output when a sync client
    /// changes only its filesystem ChangeTime. Content, path and file ID must
    /// still match the receipt, and the pin continues to exclude writers.
    #[cfg(windows)]
    pub(crate) fn pin_verified_output(&self, cancel: &AtomicBool) -> io::Result<ReadPin> {
        self.pin_read_only_inner(cancel, true)
    }
    #[cfg(windows)]
    fn pin_read_only_inner(&self, cancel: &AtomicBool, output: bool) -> io::Result<ReadPin> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| uncertain("Input has no parent"))?;
        let directory = crate::output_commit::journal_io::LockedDirectory::open(parent)?;
        let file = directory.read_locked(&self.path)?;
        let current = fingerprint(&file, cancel)?;
        if !(current == self.identity || (output && same_verified_output(&current, &self.identity))) {
            return Err(identity_mismatch(&self.identity, &current, "Input changed before it could be pinned"));
        }
        if output { self.assert_output_unchanged(cancel)?; } else { self.assert_unchanged(cancel)?; }
        Ok(ReadPin {
            _directory: directory,
            file,
            identity: self.identity.clone(),
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn capture(path: &Path, cancel: &AtomicBool) -> io::Result<Self> {
        Self::capture_inner(path, cancel, false)
    }
    pub(crate) fn capture_output(path: &Path, cancel: &AtomicBool) -> io::Result<Self> {
        Self::capture_inner(path, cancel, true)
    }
    fn capture_inner(path: &Path, cancel: &AtomicBool, output: bool) -> io::Result<Self> {
        cancelled(cancel)?;
        let absolute = std::path::absolute(path)?;
        let metadata = fs::symlink_metadata(&absolute)?;
        if metadata.file_type().is_symlink()
            || normalize(&fs::canonicalize(&absolute)?) != normalize(&absolute)
        {
            return Err(uncertain(
                "Source identity is uncertain: add the actual file instead of an alias",
            ));
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let handle = options.open(&absolute)?;
        #[cfg(windows)]
        if absolute.to_str().is_none()
            || actual_handle_path(&handle)?.to_str().is_none()
            || normalize(&actual_handle_path(&handle)?) != normalize(&absolute)
        {
            return Err(uncertain(
                "Opened source path differs from the requested path",
            ));
        }
        // Re-open after hashing to detect path replacement. A sync client can
        // change attributes between reads; retry when file content and identity
        // match, while requiring a stable full identity for original files.
        let mut identity = fingerprint(&handle, cancel)?;
        let mut matched = false;
        for attempt in 0..4 {
            let current = options.open(&absolute)?;
            let next = fingerprint(&current, cancel)?;
            if next == identity || (output && same_verified_output(&next, &identity)) {
                identity = next;
                matched = true;
                break;
            }
            if !same_verified_output(&next, &identity) || attempt == 3 {
                break;
            }
            cancelled(cancel)?;
            thread::sleep(Duration::from_millis(100 * (attempt + 1)));
            identity = fingerprint(&handle, cancel)?;
        }
        if !matched {
            return Err(uncertain("Source was replaced during identity capture"));
        }
        Ok(Self {
            path: absolute,
            identity,
            handle,
        })
    }
    pub fn assert_unchanged(&self, cancel: &AtomicBool) -> io::Result<()> {
        let held = fingerprint(&self.handle, cancel)?;
        if held != self.identity {
            return Err(identity_mismatch(&self.identity, &held,
                "Source changed during conversion; original left untouched",
            ));
        }
        let current = Self::capture(&self.path, cancel)?;
        if current.identity != self.identity {
            return Err(identity_mismatch(&self.identity, &current.identity,
                "Source was replaced during conversion; original left untouched",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    #[cfg(windows)]
    #[test]
    fn alias_identity_does_not_require_reading_a_locked_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = temporary();
        let path = root.join("locked.png");
        fs::write(&path, b"other catalog file").unwrap();
        let expected = catalog_identity_key(&path).unwrap();
        let locked = OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert_eq!(catalog_identity_key(&path).unwrap(), expected);
        drop(locked);
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn output_check_allows_metadata_only_changes_but_not_content_changes() {
        use std::os::windows::fs::FileTimesExt;
        let root = temporary();
        let path = root.join("stage.jxl");
        fs::write(&path, b"verified output").unwrap();
        let cancel = AtomicBool::new(false);
        let snapshot = SourceSnapshot::capture(&path, &cancel).unwrap();
        // Windows may batch the initial write and metadata change into the
        // same change-time tick when the test runs under heavy parallel load.
        std::thread::sleep(Duration::from_millis(50));
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_times(std::fs::FileTimes::new().set_created(
            UNIX_EPOCH + Duration::from_secs(1_500_000_000),
        )).unwrap();
        drop(file);
        assert!(snapshot.assert_output_unchanged(&cancel).is_ok());
        assert_eq!(snapshot.assert_unchanged(&cancel).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(snapshot.pin_read_only(&cancel).err().unwrap().kind(), io::ErrorKind::WouldBlock);
        let output_pin = snapshot.pin_verified_output(&cancel).unwrap();
        drop(output_pin);
        fs::write(&path, b"modified output").unwrap();
        assert_eq!(snapshot.assert_unchanged(&cancel).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(snapshot.assert_output_unchanged(&cancel).is_err());
        assert!(snapshot.pin_verified_output(&cancel).is_err());
        drop(snapshot);
        fs::remove_dir_all(root).unwrap();
    }
    fn temporary() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "jxlbc-id-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        p
    }
    #[test]
    fn detects_content_change_and_preserves_original() {
        let dir = temporary();
        let p = dir.join("source.png");
        fs::write(&p, b"before").unwrap();
        let flag = AtomicBool::new(false);
        let snap = SourceSnapshot::capture(&p, &flag).unwrap();
        assert!(snap.assert_unchanged(&flag).is_ok());
        fs::write(&p, b"after!").unwrap();
        assert!(snap.assert_unchanged(&flag).is_err());
        assert_eq!(fs::read(&p).unwrap(), b"after!");
        drop(snap);
        fs::remove_dir_all(dir).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn read_pin_allows_reads_but_blocks_mutation_and_replacement() {
        let dir = temporary();
        let path = dir.join("source.exr");
        let replacement = dir.join("replacement.exr");
        fs::write(&path, b"original").unwrap();
        fs::write(&replacement, b"other").unwrap();
        let cancel = AtomicBool::new(false);
        let snapshot = SourceSnapshot::capture(&path, &cancel).unwrap();
        let pin = snapshot.pin_read_only(&cancel).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert!(fs::write(&path, b"tampered").is_err());
        assert!(fs::remove_file(&path).is_err());
        assert!(fs::rename(&path, dir.join("moved.exr")).is_err());
        assert!(fs::rename(&replacement, &path).is_err());
        assert!(fs::rename(&dir, dir.with_extension("moved")).is_err());
        pin.assert_unchanged(&cancel).unwrap();
        drop(pin);
        drop(snapshot);
        fs::remove_dir_all(dir).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn read_pin_refuses_existing_writable_handle() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        let dir = temporary();
        let path = dir.join("source.exr");
        fs::write(&path, b"original").unwrap();
        let writer = OpenOptions::new()
            .write(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&path)
            .unwrap();
        let cancel = AtomicBool::new(false);
        let snapshot = SourceSnapshot::capture(&path, &cancel).unwrap();
        assert!(snapshot.pin_read_only(&cancel).is_err());
        drop(writer);
        assert!(snapshot.pin_read_only(&cancel).is_ok());
        drop(snapshot);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn cancellation_is_reported() {
        let dir = temporary();
        let p = dir.join("source.png");
        fs::write(&p, b"abc").unwrap();
        assert_eq!(
            SourceSnapshot::capture(&p, &AtomicBool::new(true))
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::Interrupted
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn output_identity_allows_only_change_time_difference() {
        let a = SourceIdentity {
            device: "1".into(),
            inode: "2".into(),
            size: 3,
            modified: "4".into(),
            changed: "5".into(),
            sha256: "a".into(),
        };
        let mut b = a.clone();
        b.changed = "6".into();
        assert!(!same_identity(&a, &b));
        assert!(same_verified_output(&a, &b));
        b.sha256 = "b".into();
        assert!(!same_verified_output(&a, &b));
    }
    #[test]
    fn sha256_matches_known_value() {
        let dir = temporary();
        let p = dir.join("source.png");
        fs::write(&p, b"abc").unwrap();
        let snap = SourceSnapshot::capture(&p, &AtomicBool::new(false)).unwrap();
        assert_eq!(
            snap.identity.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        drop(snap);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn detects_replacement_even_with_identical_content() {
        let dir = temporary();
        let path = dir.join("source.png");
        let replacement = dir.join("replacement.png");
        fs::write(&path, b"identical").unwrap();
        fs::write(&replacement, b"identical").unwrap();
        let cancel = AtomicBool::new(false);
        let snapshot = SourceSnapshot::capture(&path, &cancel).unwrap();
        fs::remove_file(&path).unwrap();
        fs::rename(&replacement, &path).unwrap();
        assert!(snapshot.assert_unchanged(&cancel).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"identical");
        drop(snapshot);
        fs::remove_dir_all(dir).unwrap();
    }
}
