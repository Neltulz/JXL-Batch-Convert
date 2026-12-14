//! Conservative Windows settings replacement. Existing data is moved to an
//! identity-bound backup before publication; interrupted files are retained for
//! review rather than removed or automatically recovered.
use crate::settings::Settings;
use std::{io, path::Path};

#[cfg(not(windows))]
pub fn replace(_: &Path, _: &Settings) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Safe settings replacement requires Windows",
    ))
}

#[cfg(windows)]
pub fn replace(directory: &Path, settings: &Settings) -> io::Result<()> {
    replace_with_hook(directory, settings, |_| {})
}

#[cfg(windows)]
fn replace_with_hook(
    directory: &Path,
    settings: &Settings,
    after_backup: impl FnOnce(&Path),
) -> io::Result<()> {
    use crate::output_commit::journal_io::LockedDirectory;
    use std::{
        ffi::OsStr,
        fs::OpenOptions,
        io::{Read, Write},
        mem::{offset_of, size_of},
        os::windows::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
        ptr,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, FileRenameInfo, SetFileInformationByHandle, DELETE,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_RENAME_INFO,
    };

    fn rename(file: &std::fs::File, destination: &Path) -> io::Result<()> {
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
    }
    fn remove_handle(file: &std::fs::File) -> io::Result<()> {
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

    let _locked = LockedDirectory::open(directory)?;
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Unrecognized settings artifact")
        })?;
        if name.starts_with(".tauri-settings-write-")
            || name.starts_with(".tauri-settings-backup-")
            || name.starts_with(".tauri-settings-import-")
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Previous settings transaction needs review",
            ));
        }
    }
    let destination = directory.join("tauri-settings-v1.json");
    let mut old = match OpenOptions::new()
        .read(true)
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&destination)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return crate::settings_import_store::create_new(directory, settings)
        }
        Err(error) => return Err(error),
    };
    let metadata = old.metadata()?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || metadata.len() > 1024 * 1024
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Existing settings cannot be safely replaced",
        ));
    }
    let mut old_bytes = Vec::new();
    (&mut old)
        .take(1024 * 1024 + 1)
        .read_to_end(&mut old_bytes)?;
    if old_bytes.len() > 1024 * 1024 || serde_json::from_slice::<Settings>(&old_bytes).is_err() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Existing settings are invalid; retained",
        ));
    }

    let id = uuid::Uuid::new_v4();
    let temporary = directory.join(format!(".tauri-settings-write-{id}.tmp"));
    let backup = directory.join(format!(".tauri-settings-backup-{id}.json"));
    let mut stage = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .access_mode(FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&temporary)?;
    let write_result = (|| {
        serde_json::to_writer_pretty(&mut stage, settings).map_err(io::Error::other)?;
        stage.write_all(b"\n")?;
        stage.sync_all()?;
        Ok::<_, io::Error>(())
    })();
    if let Err(error) = write_result {
        let _ = remove_handle(&stage);
        return Err(error);
    }
    if let Err(error) = rename(&old, &backup) {
        let _ = remove_handle(&stage);
        return Err(error);
    }
    after_backup(&destination);
    if let Err(error) = rename(&stage, &destination) {
        let restored = rename(&old, &destination);
        let _ = remove_handle(&stage);
        return match restored {
            Ok(()) => Err(error),
            Err(_) => Err(io::Error::other(format!(
                "Settings publication failed; previous settings retained at {}",
                backup.display()
            ))),
        };
    }
    // Publication committed; failed cleanup is reported and the backup retained.
    remove_handle(&old).map_err(|_| {
        io::Error::other(format!(
            "Settings saved but previous settings backup retained at {}",
            backup.display()
        ))
    })?;
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    fn dir() -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("jxl-settings-replace-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&p).unwrap();
        p
    }
    #[test]
    fn replaces_valid_settings_and_cleans_owned_backup() {
        let root = dir();
        crate::settings_import_store::create_new(&root, &Settings::defaults("old", 4)).unwrap();
        replace(&root, &Settings::defaults("new", 4)).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("tauri-settings-v1.json")).unwrap())
                .unwrap();
        assert_eq!(value["cjxlPath"], "new");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn preserves_invalid_settings() {
        let root = dir();
        let path = root.join("tauri-settings-v1.json");
        fs::write(&path, b"invalid").unwrap();
        assert!(replace(&root, &Settings::defaults("new", 4)).is_err());
        assert_eq!(fs::read(path).unwrap(), b"invalid");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn refuses_prior_transaction_artifact() {
        let root = dir();
        let path = root.join(".tauri-settings-backup-test.json");
        fs::write(&path, b"retain").unwrap();
        assert!(replace(&root, &Settings::defaults("new", 4)).is_err());
        assert_eq!(fs::read(path).unwrap(), b"retain");
        assert!(!root.join("tauri-settings-v1.json").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn locked_existing_file_is_not_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = dir();
        crate::settings_import_store::create_new(&root, &Settings::defaults("old", 4)).unwrap();
        let path = root.join("tauri-settings-v1.json");
        let bytes = fs::read(&path).unwrap();
        let guard = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(replace(&root, &Settings::defaults("new", 4)).is_err());
        drop(guard);
        assert_eq!(fs::read(path).unwrap(), bytes);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn locked_directory_cannot_be_replaced_during_transaction() {
        let root = dir();
        let moved = root.with_extension("moved");
        let guard = crate::output_commit::journal_io::LockedDirectory::open(&root).unwrap();
        let attempt = fs::rename(&root, &moved);
        drop(guard);
        if attempt.is_ok() {
            fs::rename(&moved, &root).unwrap();
        }
        assert!(attempt.is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn locked_ancestor_cannot_be_replaced_during_transaction() {
        let root = dir();
        let nested = root.join("nested");
        fs::create_dir(&nested).unwrap();
        let moved = root.with_extension("moved");
        let guard = crate::output_commit::journal_io::LockedDirectory::open(&nested).unwrap();
        let attempt = fs::rename(&root, &moved);
        drop(guard);
        if attempt.is_ok() {
            fs::rename(&moved, &root).unwrap();
        }
        assert!(attempt.is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn replacing_a_hardlink_does_not_modify_the_other_link() {
        let root = dir();
        let other = root.join("other.json");
        fs::write(
            &other,
            serde_json::to_vec(&Settings::defaults("old", 4)).unwrap(),
        )
        .unwrap();
        fs::hard_link(&other, root.join("tauri-settings-v1.json")).unwrap();
        let old = fs::read(&other).unwrap();
        replace(&root, &Settings::defaults("new", 4)).unwrap();
        assert_eq!(fs::read(other).unwrap(), old);
        let current: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("tauri-settings-v1.json")).unwrap())
                .unwrap();
        assert_eq!(current["cjxlPath"], "new");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn competing_destination_is_never_overwritten_and_previous_settings_survive() {
        let root = dir();
        crate::settings_import_store::create_new(&root, &Settings::defaults("old", 4)).unwrap();
        let original = fs::read(root.join("tauri-settings-v1.json")).unwrap();
        let result = replace_with_hook(&root, &Settings::defaults("new", 4), |destination| {
            fs::write(destination, b"competing file").unwrap()
        });
        assert!(result.is_err());
        assert_eq!(
            fs::read(root.join("tauri-settings-v1.json")).unwrap(),
            b"competing file"
        );
        let backups: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".tauri-settings-backup-")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read(&backups[0]).unwrap(), original);
        fs::remove_dir_all(root).unwrap();
    }
}
