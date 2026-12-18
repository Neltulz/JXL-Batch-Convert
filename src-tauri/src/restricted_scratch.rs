//! Restricted random scratch directory for private archive creation.
//! A same-user process or pre-existing handle can still bypass this ACL.
use crate::output_commit::journal_io::LockedDirectory;
use std::{
    io::{self, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{Security::SECURITY_ATTRIBUTES, Storage::FileSystem::CreateDirectoryW};
#[link(name = "advapi32")]
unsafe extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        text: *const u16,
        revision: u32,
        descriptor: *mut *mut core::ffi::c_void,
        size: *mut u32,
    ) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(memory: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
}
pub struct RestrictedScratch {
    pub path: PathBuf,
    _parent: LockedDirectory,
    _directory: LockedDirectory,
    entries: Vec<(PathBuf, crate::source_identity::SourceIdentity)>,
    sealed: bool,
}
impl RestrictedScratch {
    pub fn create(root: &Path) -> io::Result<Self> {
        let parent = LockedDirectory::open(root)?;
        let path = root.join(format!("jxl-archive-create-{}", uuid::Uuid::new_v4()));
        let sddl: Vec<u16> = "D:P(A;;FA;;;SY)(A;;FA;;;OW)"
            .encode_utf16()
            .chain([0])
            .collect();
        let mut descriptor = ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let security = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let ok = unsafe { CreateDirectoryW(name.as_ptr(), &security) };
        let error = if ok == 0 {
            Some(io::Error::last_os_error())
        } else {
            None
        };
        unsafe { LocalFree(descriptor) };
        if let Some(e) = error {
            return Err(e);
        }
        let directory = LockedDirectory::open(&path)?;
        crate::batch_staging::track_directory(&path, &directory)?;
        Ok(Self {
            path,
            _parent: parent,
            _directory: directory,
            entries: Vec::new(),
            sealed: false,
        })
    }
    /// Record only direct files created or verified by the caller while this
    /// live directory capability is held. No pathname alone authorizes cleanup.
    pub fn register(
        &mut self,
        path: &Path,
        expected: &crate::source_identity::SourceIdentity,
    ) -> io::Result<()> {
        if self.sealed
            || path.parent() != Some(self.path.as_path())
            || self.entries.iter().any(|(p, _)| p == path)
        {
            return Err(io::Error::other("Invalid scratch ownership registration"));
        }
        let snapshot = crate::source_identity::SourceSnapshot::capture(
            path,
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        if &snapshot.identity != expected {
            return Err(io::Error::other("Scratch file identity changed"));
        }
        self.entries.push((path.to_owned(), expected.clone()));
        Ok(())
    }
    /// The manifest supports review after interruption. Without this live
    /// capability, the manifest is untrusted and cannot authorize deletion.
    pub fn seal(&mut self) -> io::Result<()> {
        if self.sealed {
            return Err(io::Error::other("Scratch manifest already sealed"));
        }
        let path = self.path.join(".jxl-archive-owned.json");
        let value = serde_json::json!({"version":1,"directory":self.path,"directoryIdentity":self._directory.identity(),"entries":self.entries.iter().map(|(p,i)|serde_json::json!({"path":p,"identity":i})).collect::<Vec<_>>(),"recovery":"review-only"});
        let bytes = serde_json::to_vec(&value).map_err(io::Error::other)?;
        if bytes.len() > 65536 {
            return Err(io::Error::other("Scratch manifest too large"));
        }
        let mut file = self._directory.create_new(&path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        let snapshot = crate::source_identity::SourceSnapshot::capture(
            &path,
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        self.entries.push((path, snapshot.identity));
        self.sealed = true;
        Ok(())
    }
    /// Delete only the complete, exact set of recorded leaves through exclusive
    /// no-follow handles. The empty scratch directory is deliberately retained.
    pub fn cleanup(self, protected: &[crate::source_identity::SourceIdentity]) -> io::Result<()> {
        use crate::source_identity::fingerprint;
        use std::{
            fs::OpenOptions,
            mem::{size_of, zeroed},
            os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
            sync::atomic::AtomicBool,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle,
            BY_HANDLE_FILE_INFORMATION, DELETE, FILE_DISPOSITION_INFO,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
        };
        if !self.sealed {
            return Err(io::Error::other(
                "Scratch is not sealed; retained for review",
            ));
        }
        let mut seen = std::collections::HashSet::new();
        for entry in std::fs::read_dir(&self.path)? {
            let path = entry?.path();
            if !self.entries.iter().any(|(p, _)| p == &path) || !seen.insert(path) {
                return Err(io::Error::other(
                    "Unexpected scratch entry; retained for review",
                ));
            }
        }
        if seen.len() != self.entries.len() {
            return Err(io::Error::other(
                "Scratch entry missing; retained for review",
            ));
        }
        let mut handles = Vec::new();
        for (path, identity) in &self.entries {
            if protected
                .iter()
                .any(|p| p.device == identity.device && p.inode == identity.inode)
            {
                return Err(io::Error::other(
                    "Scratch aliases protected input; retained for review",
                ));
            }
            let file = OpenOptions::new()
                .read(true)
                .access_mode(FILE_GENERIC_READ | DELETE)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)?;
            let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
            if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
                return Err(io::Error::last_os_error());
            }
            if info.nNumberOfLinks != 1
                || info.dwFileAttributes & 0x410 != 0
                || &fingerprint(&file, &AtomicBool::new(false))? != identity
            {
                return Err(io::Error::other(
                    "Scratch identity changed; retained for review",
                ));
            }
            handles.push(file);
        }
        for file in &handles {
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
        }
        drop(handles);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    fn fixture() -> PathBuf {
        let root = std::env::temp_dir().join(format!("jxl-owned-cleanup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        root
    }
    fn registered(
        root: &Path,
    ) -> (
        RestrictedScratch,
        PathBuf,
        crate::source_identity::SourceIdentity,
    ) {
        let mut owned = RestrictedScratch::create(root).unwrap();
        let file = owned.path.join("preview.jxl");
        std::fs::write(&file, b"app-owned fixture").unwrap();
        let identity =
            crate::source_identity::SourceSnapshot::capture(&file, &AtomicBool::new(false))
                .unwrap()
                .identity;
        owned.register(&file, &identity).unwrap();
        owned.seal().unwrap();
        (owned, file, identity)
    }
    #[test]
    fn cleanup_removes_only_recorded_leaves_and_preserves_other_files() {
        let root = fixture();
        let source = root.join("source.psd");
        std::fs::write(&source, b"original").unwrap();
        let protected =
            crate::source_identity::SourceSnapshot::capture(&source, &AtomicBool::new(false))
                .unwrap()
                .identity;
        let (owned, file, _) = registered(&root);
        let directory = owned.path.clone();
        owned.cleanup(&[protected]).unwrap();
        assert!(!file.exists());
        assert!(directory.exists());
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cleanup_refuses_changed_unknown_hardlinked_or_protected_entries() {
        for scenario in ["changed", "unknown", "hardlink", "protected"] {
            let root = fixture();
            let (owned, file, identity) = registered(&root);
            match scenario {
                "changed" => std::fs::write(&file, b"modified").unwrap(),
                "unknown" => std::fs::write(owned.path.join("unexpected"), b"preserve").unwrap(),
                "hardlink" => std::fs::hard_link(&file, root.join("outside-link")).unwrap(),
                _ => (),
            }
            let protected = if scenario == "protected" {
                vec![identity]
            } else {
                vec![]
            };
            assert!(owned.cleanup(&protected).is_err(), "{scenario}");
            assert!(file.exists());
            if scenario == "unknown" {
                assert_eq!(
                    std::fs::read(file.parent().unwrap().join("unexpected")).unwrap(),
                    b"preserve"
                );
            }
            if scenario == "hardlink" {
                assert_eq!(
                    std::fs::read(root.join("outside-link")).unwrap(),
                    b"app-owned fixture"
                );
            }
            std::fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    fn restart_inventory_never_cleans_and_rejects_tampered_manifest() {
        let root = fixture();
        let (owned, file, _) = registered(&root);
        let directory = owned.path.clone();
        drop(owned);
        assert_eq!(review(&root).unwrap()[0].1, "unverified-needs-review");
        assert!(file.exists());
        std::fs::write(directory.join(".jxl-archive-owned.json"), b"tampered").unwrap();
        assert_eq!(review(&root).unwrap()[0].1, "invalid-needs-review");
        assert_eq!(std::fs::read(&file).unwrap(), b"app-owned fixture");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn owner_can_write_and_root_cannot_be_renamed() {
        let root = std::env::temp_dir().join(format!("jxl-restricted-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let owned = RestrictedScratch::create(&root).unwrap();
        std::fs::write(owned.path.join("owned"), b"fixture").unwrap();
        assert!(std::fs::rename(&owned.path, root.join("other")).is_err());
        drop(owned);
        std::fs::remove_dir_all(root).unwrap();
    }
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScratchManifest {
    version: u8,
    directory: PathBuf,
    directory_identity: (String, String),
    entries: Vec<ScratchEntry>,
    recovery: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ScratchEntry {
    path: PathBuf,
    identity: crate::source_identity::SourceIdentity,
}
/// Untrusted crash inventory. It never opens listed leaves or authorizes cleanup.
pub fn review(root: &Path) -> io::Result<Vec<(PathBuf, &'static str)>> {
    use std::{collections::HashSet, io::Read};
    let _root = LockedDirectory::open(root)?;
    let mut result = Vec::new();
    for (index, item) in std::fs::read_dir(root)?.enumerate() {
        if index >= 100000 {
            return Err(io::Error::other("Scratch review inventory exceeds limit"));
        }
        let item = item?;
        let name = item.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(id) = name.strip_prefix("jxl-archive-create-") else {
            continue;
        };
        let path = item.path();
        if !uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id) {
            result.push((path, "invalid-needs-review"));
            continue;
        }
        let valid = (|| -> io::Result<bool> {
            let dir = LockedDirectory::open(&path)?;
            let mut bytes = Vec::new();
            dir.read_locked(&path.join(".jxl-archive-owned.json"))?
                .take(65537)
                .read_to_end(&mut bytes)?;
            if bytes.len() > 65536 {
                return Ok(false);
            }
            let record: ScratchManifest =
                serde_json::from_slice(&bytes).map_err(io::Error::other)?;
            if record.version != 1
                || record.directory != path
                || &record.directory_identity != dir.identity()
                || record.recovery != "review-only"
                || record.entries.len() > 128
            {
                return Ok(false);
            }
            let mut paths = HashSet::new();
            for entry in record.entries {
                let identity = entry.identity;
                if entry.path.parent() != Some(path.as_path())
                    || !paths.insert(entry.path)
                    || identity.device.is_empty()
                    || identity.device == "0"
                    || identity.inode.is_empty()
                    || identity.inode == "0"
                    || identity.sha256.len() != 64
                    || !identity.sha256.bytes().all(|v| v.is_ascii_hexdigit())
                {
                    return Ok(false);
                }
            }
            Ok(true)
        })()
        .unwrap_or(false);
        result.push((
            path,
            if valid {
                "unverified-needs-review"
            } else {
                "invalid-needs-review"
            },
        ));
    }
    Ok(result)
}
