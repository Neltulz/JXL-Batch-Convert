//! Identity-bound reservation for app-created decoder outputs. A reservation
//! does not impose a live storage quota; do not expose the decoder path until
//! subprocess output is hard-bounded and recovery is integrated.
#[cfg(windows)]
mod windows {
    use crate::{
        output_commit::journal_io::LockedDirectory,
        source_identity::{fingerprint, SourceIdentity, SourceSnapshot},
    };
    use std::{
        fs::{File, OpenOptions},
        io,
        mem::size_of,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
        path::{Path, PathBuf},
        sync::atomic::AtomicBool,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    pub struct OwnedScratch {
        path: PathBuf,
        guard: File,
        directory: LockedDirectory,
        initial: SourceIdentity,
    }
    impl OwnedScratch {
        /// Reserve an exact nonexistent direct child under an already existing
        /// trusted directory, preventing deletion or replacement while held.
        pub fn create(directory: &Path, name: &str) -> io::Result<Self> {
            if name.is_empty()
                || Path::new(name).components().count() != 1
                || name == "."
                || name == ".."
                || name.contains(['/', '\\', ':'])
            {
                return Err(io::Error::other("Invalid scratch filename"));
            }
            let directory_guard = LockedDirectory::open(directory)?;
            let path = directory.join(name);
            let guard = OpenOptions::new()
                .write(true)
                .create_new(true)
                .access_mode(FILE_GENERIC_READ)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)?;
            let identity = SourceSnapshot::capture(&path, &AtomicBool::new(false))?.identity;
            if identity.size != 0 {
                return Err(io::Error::other("New scratch file is not empty"));
            }
            Ok(Self {
                path,
                guard,
                directory: directory_guard,
                initial: identity,
            })
        }
        pub fn path(&self) -> &Path {
            &self.path
        }
        /// Capture the result only if it still identifies the file reserved by
        /// this instance. Bytes are not trusted until separately validated.
        pub fn capture(&self, cancel: &AtomicBool) -> io::Result<SourceSnapshot> {
            let snapshot = SourceSnapshot::capture(&self.path, cancel)?;
            if snapshot.identity.device != self.initial.device
                || snapshot.identity.inode != self.initial.inode
            {
                return Err(io::Error::other("Scratch identity changed"));
            }
            Ok(snapshot)
        }
        pub fn cleanup(self, expected: &SourceIdentity) -> io::Result<()> {
            self.cleanup_with(expected, || {})
        }
        fn cleanup_with(
            self,
            expected: &SourceIdentity,
            before_reopen: impl FnOnce(),
        ) -> io::Result<()> {
            let Self {
                path,
                guard,
                directory: _directory,
                initial,
            } = self;
            if expected.device != initial.device || expected.inode != initial.inode {
                return Err(io::Error::other("Scratch ownership mismatch"));
            }
            drop(guard);
            before_reopen();
            let file = OpenOptions::new()
                .read(true)
                .access_mode(FILE_GENERIC_READ | DELETE)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)?;
            if &fingerprint(&file, &AtomicBool::new(false))? != expected {
                return Err(io::Error::other("Scratch changed; retained for review"));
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
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{fs, time::Duration};
        #[test]
        fn oiio_cannot_replace_reserved_file_and_cleanup_preserves_ownership() {
            let root = std::env::temp_dir().join(format!("jxl-iff-owned-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let owned = OwnedScratch::create(&root, "decoded.png").unwrap();
            let tool = Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join("bin/oiiotool.exe");
            assert!(tool.is_file());
            let cancel = AtomicBool::new(false);
            let result = crate::process_runner::run_tool(
                &tool,
                &[
                    "--create".into(),
                    "2x2".into(),
                    "3".into(),
                    "-d".into(),
                    "uint8".into(),
                    "-o".into(),
                    owned.path().as_os_str().to_owned(),
                ],
                &cancel,
                Duration::from_secs(15),
            );
            assert!(
                result.is_err(),
                "OIIO unexpectedly replaced the reserved file"
            );
            let snapshot = owned.capture(&cancel).unwrap();
            assert_eq!(snapshot.identity.size, 0);
            assert!(fs::rename(owned.path(), root.join("renamed.png")).is_err());
            let expected = snapshot.identity.clone();
            drop(snapshot);
            owned.cleanup(&expected).unwrap();
            assert!(!root.join("decoded.png").exists());
            // OIIO may retain its own failed-output temporary file in this
            // disposable test directory; it is never treated as app-owned.
            fs::remove_dir_all(root).unwrap();
        }
        #[test]
        fn replacement_after_guard_release_is_retained() {
            let root = std::env::temp_dir().join(format!("jxl-iff-owned-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let owned = OwnedScratch::create(&root, "decoded.png").unwrap();
            fs::write(owned.path(), b"original").unwrap();
            let expected = owned
                .capture(&AtomicBool::new(false))
                .unwrap()
                .identity
                .clone();
            let path = owned.path().to_owned();
            let old = root.join("old.png");
            assert!(owned
                .cleanup_with(&expected, || {
                    fs::rename(&path, &old).unwrap();
                    fs::write(&path, b"foreign").unwrap();
                })
                .is_err());
            assert_eq!(fs::read(&path).unwrap(), b"foreign");
            assert_eq!(fs::read(&old).unwrap(), b"original");
            fs::remove_file(path).unwrap();
            fs::remove_file(old).unwrap();
            fs::remove_dir(root).unwrap();
        }
    }
}
#[cfg(windows)]
#[allow(unused_imports)]
pub use windows::OwnedScratch;
