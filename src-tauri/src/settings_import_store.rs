//! Windows-only atomic no-replace settings creation. Existing settings are
//! never opened for writing or replaced by this path.
use crate::settings::Settings;
use std::{io, path::Path};

#[cfg(not(windows))]
pub fn create_new(_: &Path, _: &Settings) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Safe settings import requires Windows",
    ))
}

#[cfg(windows)]
pub fn create_new(directory: &Path, settings: &Settings) -> io::Result<()> {
    use crate::output_commit::journal_io::LockedDirectory;
    use std::{
        ffi::OsStr,
        fs::OpenOptions,
        io::Write,
        mem::{offset_of, size_of},
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
        ptr,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, FileRenameInfo, SetFileInformationByHandle, DELETE,
        FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        FILE_RENAME_INFO,
    };
    let _directory = LockedDirectory::open(directory)?;
    let temporary = directory.join(format!(
        ".tauri-settings-import-{}.tmp",
        uuid::Uuid::new_v4()
    ));
    let destination = directory.join("tauri-settings-v1.json");
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .access_mode(FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&temporary)?;
    let result = (|| {
        serde_json::to_writer_pretty(&mut file, settings).map_err(io::Error::other)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        let value = destination
            .to_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid settings path"))?;
        let absolute = format!(r"\\?\{}", value.strip_prefix(r"\\?\").unwrap_or(value));
        let name: Vec<u16> = OsStr::new(&absolute).encode_wide().collect();
        let bytes = offset_of!(FILE_RENAME_INFO, FileName) + (name.len() + 1) * 2;
        let mut buffer = vec![0u64; bytes.div_ceil(size_of::<u64>())];
        let info = buffer.as_mut_ptr() as *mut FILE_RENAME_INFO;
        unsafe {
            (*info).Anonymous.ReplaceIfExists = 0;
            (*info).RootDirectory = ptr::null_mut();
            (*info).FileNameLength = (name.len() * 2) as u32;
            ptr::copy_nonoverlapping(name.as_ptr(), (*info).FileName.as_mut_ptr(), name.len());
            if SetFileInformationByHandle(
                file.as_raw_handle() as _,
                FileRenameInfo,
                info as _,
                bytes as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    })();
    if result.is_err() {
        // The handle still identifies our exact temporary file; never delete a
        // potentially replaced pathname. If cleanup fails, retain it for review.
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle() as _,
                FileDispositionInfo,
                &disposition as *const _ as _,
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            );
        }
    }
    result
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn creates_new_settings_but_never_replaces_existing() {
        let root =
            std::env::temp_dir().join(format!("jxl-settings-import-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        create_new(&root, &Settings::defaults("first", 4)).unwrap();
        let path = root.join("tauri-settings-v1.json");
        let first = fs::read(&path).unwrap();
        assert!(create_new(&root, &Settings::defaults("second", 4)).is_err());
        assert_eq!(fs::read(path).unwrap(), first);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn concurrent_creations_have_one_winner() {
        use std::sync::{Arc, Barrier};
        let root =
            std::env::temp_dir().join(format!("jxl-settings-import-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let workers: Vec<_> = ["first", "second"]
            .into_iter()
            .map(|name| {
                let root = root.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    create_new(&root, &Settings::defaults(name, 4))
                })
            })
            .collect();
        let successes = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .filter(|result| result.is_ok())
            .count();
        assert_eq!(successes, 1);
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("tauri-settings-v1.json")).unwrap())
                .unwrap();
        assert!(["first", "second"].contains(&saved["cjxlPath"].as_str().unwrap()));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
