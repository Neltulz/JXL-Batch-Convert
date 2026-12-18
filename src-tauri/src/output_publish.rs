//! Windows-only, identity-checked publication of an app-owned staged output.
//!
//! This operation does not authorize any original-file action. The caller must
//! independently verify the image and persist recovery records before invoking
//! it. It supports local same-directory publication and explicitly bound
//! same-volume JXL stages. It fails
//! closed if a path or file cannot be held exclusively. The caller must drop
//! `VerifiedStage`'s read handle before calling; its captured identity remains
//! necessary. Only a planned JXL commit may displace an existing file.

use crate::{output_transaction::StagedOutput, source_identity::SourceIdentity};
use std::{io, path::Path, sync::atomic::AtomicBool};

/// A collision is reported only when the kernel definitively rejected the
/// no-replace rename. All post-rename errors remain uncertain.
#[derive(Debug)]
pub(crate) enum PublishFailure {
    Collision,
    Other(io::Error),
}
#[cfg(windows)]
pub(crate) fn publish_for_retry(
    stage: &StagedOutput,
    expected: &SourceIdentity,
    destination: &Path,
    cancel: &AtomicBool,
) -> Result<(), PublishFailure> {
    let mut rejected_collision = false;
    match windows::publish(
        stage,
        expected,
        destination,
        cancel,
        ".jxl",
        &mut rejected_collision,
        None,
    ) {
        Ok(()) => Ok(()),
        Err(_) if rejected_collision => Err(PublishFailure::Collision),
        Err(error) => Err(PublishFailure::Other(error)),
    }
}
#[cfg(not(windows))]
pub fn publish_no_clobber(
    _: &StagedOutput,
    _: &SourceIdentity,
    _: &Path,
    _: &AtomicBool,
) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Safe publication is available only on Windows",
    ))
}

#[cfg(windows)]
pub fn publish_no_clobber(
    stage: &StagedOutput,
    expected: &SourceIdentity,
    destination: &Path,
    cancel: &AtomicBool,
) -> io::Result<()> {
    windows::publish(
        stage,
        expected,
        destination,
        cancel,
        ".jxl",
        &mut false,
        None,
    )
}

#[cfg(windows)]
pub fn publish_archive_no_clobber(
    stage: &StagedOutput,
    expected: &SourceIdentity,
    destination: &Path,
    cancel: &AtomicBool,
) -> io::Result<()> {
    windows::publish(
        stage,
        expected,
        destination,
        cancel,
        ".7z",
        &mut false,
        None,
    )
}
#[cfg(not(windows))]
pub fn publish_archive_no_clobber(
    _: &StagedOutput,
    _: &SourceIdentity,
    _: &Path,
    _: &AtomicBool,
) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Safe publication is available only on Windows",
    ))
}

#[cfg(not(windows))]
pub(crate) use publish_no_clobber as publish_planned;

#[cfg(windows)]
pub(crate) fn publish_planned(
    stage: &StagedOutput,
    expected: &SourceIdentity,
    destination: &Path,
    cancel: &AtomicBool,
) -> io::Result<()> {
    let job = crate::output_collision::current();
    let replacement = job.as_ref().and_then(|j| j.get(destination));
    windows::publish(
        stage,
        expected,
        destination,
        cancel,
        ".jxl",
        &mut false,
        replacement,
    )
}

#[cfg(windows)]
mod windows {
    mod replacement;
    use super::*;
    use crate::source_identity::fingerprint;
    use std::{
        ffi::OsStr,
        fs::{File, OpenOptions},
        mem::{offset_of, size_of, zeroed},
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
        path::{Component, PathBuf, Prefix},
        ptr,
        sync::atomic::Ordering,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileRenameInfo, GetFileInformationByHandle, GetFinalPathNameByHandleW,
        SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    fn invalid(message: &str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, message)
    }
    fn normalized(path: &Path) -> io::Result<String> {
        let s = path
            .to_str()
            .ok_or_else(|| invalid("Path is not valid Unicode"))?
            .replace('/', "\\");
        let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
        Ok(s.to_ascii_lowercase())
    }
    fn final_path(file: &File) -> io::Result<PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        let mut buffer = vec![0u16; 32768];
        let len = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle() as _,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                0,
            )
        };
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        if len as usize >= buffer.len() {
            return Err(invalid("Resolved path too long"));
        }
        buffer.truncate(len as usize);
        Ok(std::ffi::OsString::from_wide(&buffer).into())
    }
    fn local_components(path: &Path) -> io::Result<Vec<PathBuf>> {
        let mut parts = path.components();
        let prefix = match parts.next() {
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) =>
            {
                prefix.as_os_str()
            }
            _ => return Err(invalid("Only absolute local-drive paths are supported")),
        };
        if !matches!(parts.next(), Some(Component::RootDir)) {
            return Err(invalid("Absolute path required"));
        }
        let mut current = PathBuf::from(prefix);
        current.push(r"\");
        let mut paths = vec![current.clone()];
        for part in parts {
            match part {
                Component::Normal(name) => {
                    current.push(name);
                    paths.push(current.clone());
                }
                _ => return Err(invalid("Path traversal is not allowed")),
            }
        }
        Ok(paths)
    }
    fn open_locked_directory(path: &Path) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
        if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0
            || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(invalid("Directory is not a non-reparse directory"));
        }
        if normalized(&final_path(&file)?)? != normalized(path)? {
            return Err(invalid("Directory identity or path is ambiguous"));
        }
        Ok(file)
    }
    fn checked_name(name: &OsStr, suffix: &str) -> io::Result<Vec<u16>> {
        let text = name
            .to_str()
            .ok_or_else(|| invalid("Invalid destination name"))?;
        if text.is_empty()
            || text == "."
            || text == ".."
            || text.ends_with([' ', '.'])
            || text
                .chars()
                .any(|c| c <= '\u{1f}' || "<>:\"/\\|?*".contains(c))
            || !text.to_ascii_lowercase().ends_with(suffix)
        {
            return Err(invalid("Invalid destination name"));
        }
        let stem = text.split('.').next().unwrap_or("").to_ascii_lowercase();
        if matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
            || (stem.len() == 4
                && (stem.starts_with("com") || stem.starts_with("lpt"))
                && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        {
            return Err(invalid("Reserved destination name"));
        }
        let wide: Vec<u16> = name.encode_wide().collect();
        if wide.len() > 255 {
            return Err(invalid("Destination name too long"));
        }
        Ok(wide)
    }

    pub fn publish(
        stage: &StagedOutput,
        expected: &SourceIdentity,
        destination: &Path,
        cancel: &AtomicBool,
        suffix: &str,
        rejected_collision: &mut bool,
        replacement: Option<&crate::output_collision::Replacement>,
    ) -> io::Result<()> {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Publication cancelled",
            ));
        }
        let source = stage.path();
        let parent = destination
            .parent()
            .ok_or_else(|| invalid("Destination has no directory"))?;
        let bound_directories = stage.lock_publication_directories(parent, suffix)?;
        if normalized(source)? == normalized(destination)? {
            return Err(invalid("Stage and destination must have different names"));
        }
        checked_name(
            destination
                .file_name()
                .ok_or_else(|| invalid("Missing destination name"))?,
            suffix,
        )?;
        let mut directories = Vec::new();
        if bound_directories.is_none() {
            for path in local_components(parent)? {
                directories.push(open_locked_directory(&path)?);
            }
        }
        // A zero share mask prevents replacement or mutation after this open.
        // It also ensures no writer/read handle, including VerifiedStage, remains.
        let file = OpenOptions::new()
            .read(true)
            .access_mode(FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(source)?;
        if normalized(&final_path(&file)?)? != normalized(source)? {
            return Err(invalid("Stage path changed"));
        }
        let actual = fingerprint(&file, cancel)?;
        if !crate::source_identity::same_verified_output(&actual, expected) {
            return Err(invalid("Staged output changed after verification"));
        }
        file.sync_all()?;
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Publication cancelled",
            ));
        }
        let old = replacement
            .map(|plan| replacement::displace(destination, plan, cancel))
            .transpose()?;
        let result = if cancel.load(Ordering::Relaxed) {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Publication cancelled",
            ))
        } else {
            rename_no_replace(&file, destination)
        };
        if let Err(error) = result {
            if let Some(old) = old {
                old.restore(destination)?;
            }
            *rejected_collision = error.kind() == io::ErrorKind::AlreadyExists;
            return Err(error);
        }
        // The rename has committed. On any subsequent error, report uncertainty
        // and leave the new name and original untouched for explicit review.
        let actual_after = fingerprint(&file, &AtomicBool::new(false))?;
        if !crate::source_identity::same_verified_output(expected, &actual_after)
            || normalized(&final_path(&file)?)? != normalized(destination)?
        {
            return Err(io::Error::other(
                "Published output could not be reverified; retain originals and review",
            ));
        }
        if let Some(old) = old {
            old.finish()?;
        }
        Ok(())
    }

    fn rename_no_replace(file: &File, destination: &Path) -> io::Result<()> {
        // FILE_RENAME_INFO is a variable-length C structure; u64 allocation
        // provides the structure's required pointer alignment on Windows.
        let destination_absolute = format!(
            r"\\?\{}",
            destination
                .to_str()
                .ok_or_else(|| invalid("Destination is not valid Unicode"))?
                .strip_prefix(r"\\?\")
                .unwrap_or(destination.to_str().unwrap())
        );
        let name: Vec<u16> = OsStr::new(&destination_absolute).encode_wide().collect();
        // Include an explicit UTF-16 NUL in the supplied buffer. Some Windows
        // rename implementations inspect it despite FileNameLength excluding it.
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
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};
    fn fixture() -> PathBuf {
        let path = std::env::temp_dir().join(format!("jxl-publish-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        path
    }
    fn stage(root: &Path) -> (StagedOutput, SourceIdentity) {
        let stage = StagedOutput::create(root, &root.join("journal")).unwrap();
        fs::write(stage.path(), b"verified output").unwrap();
        let verified = stage
            .capture_after_encoding(&AtomicBool::new(false))
            .unwrap();
        let identity = verified.identity().clone();
        drop(verified);
        (stage, identity)
    }
    #[test]
    fn publishes_verified_stage_without_touching_an_original() {
        let root = fixture();
        let original = root.join("original.png");
        fs::write(&original, b"original").unwrap();
        let (stage, identity) = stage(&root);
        let output = root.join("output.jxl");
        publish_no_clobber(&stage, &identity, &output, &AtomicBool::new(false)).unwrap();
        assert_eq!(fs::read(output).unwrap(), b"verified output");
        assert_eq!(fs::read(original).unwrap(), b"original");
        assert!(!stage.path().exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn retry_outcome_identifies_only_definite_rename_collision() {
        let root = fixture();
        let (stage, identity) = stage(&root);
        let output = root.join("out.jxl");
        fs::write(&output, b"sentinel").unwrap();
        assert!(matches!(
            publish_for_retry(&stage, &identity, &output, &AtomicBool::new(false)),
            Err(PublishFailure::Collision)
        ));
        assert_eq!(fs::read(&output).unwrap(), b"sentinel");
        assert!(stage.path().exists());
        assert!(matches!(
            publish_for_retry(
                &stage,
                &identity,
                &root.join("other.jxl"),
                &AtomicBool::new(true)
            ),
            Err(PublishFailure::Other(_))
        ));
        fs::write(stage.path(), b"changed").unwrap();
        assert!(matches!(
            publish_for_retry(
                &stage,
                &identity,
                &root.join("other.jxl"),
                &AtomicBool::new(false)
            ),
            Err(PublishFailure::Other(_))
        ));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn refuses_existing_destination_and_changed_stage() {
        let root = fixture();
        let (stage, identity) = stage(&root);
        let output = root.join("output.jxl");
        fs::write(&output, b"do not replace").unwrap();
        assert!(publish_no_clobber(&stage, &identity, &output, &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read(&output).unwrap(), b"do not replace");
        assert!(stage.path().exists());
        fs::write(stage.path(), b"changed").unwrap();
        assert!(publish_no_clobber(
            &stage,
            &identity,
            &root.join("new.jxl"),
            &AtomicBool::new(false)
        )
        .is_err());
        assert!(!root.join("new.jxl").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn refuses_cancellation_and_held_verified_handle() {
        let root = fixture();
        let (stage, identity) = stage(&root);
        let output = root.join("out.jxl");
        assert_eq!(
            publish_no_clobber(&stage, &identity, &output, &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        let held = stage
            .capture_after_encoding(&AtomicBool::new(false))
            .unwrap();
        assert!(publish_no_clobber(&stage, &identity, &output, &AtomicBool::new(false)).is_err());
        assert!(stage.path().exists());
        assert!(!output.exists());
        drop(held);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn refuses_replaced_stage_even_with_same_contents() {
        let root = fixture();
        let (stage, identity) = stage(&root);
        let saved = root.join("retained-stage");
        fs::rename(stage.path(), &saved).unwrap();
        fs::write(stage.path(), b"verified output").unwrap();
        let output = root.join("out.jxl");
        assert!(publish_no_clobber(&stage, &identity, &output, &AtomicBool::new(false)).is_err());
        assert!(!output.exists());
        assert!(saved.exists());
        assert!(stage.path().exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn refuses_junction_in_destination_ancestry() {
        use std::process::Command;
        let root = fixture();
        let real = root.join("real");
        let alias = root.join("alias");
        fs::create_dir(&real).unwrap();
        fs::create_dir(real.join("inner")).unwrap();
        let status = Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&alias)
            .arg(&real)
            .output()
            .unwrap();
        assert!(status.status.success(), "Could not create junction fixture");
        let stage = StagedOutput::create(&alias.join("inner"), &root.join("journal")).unwrap();
        fs::write(stage.path(), b"verified output").unwrap();
        let actual = real.join("inner").join(stage.path().file_name().unwrap());
        let verified =
            crate::source_identity::SourceSnapshot::capture(&actual, &AtomicBool::new(false))
                .unwrap();
        let identity = verified.identity.clone();
        drop(verified);
        let output = alias.join("inner").join("out.jxl");
        assert!(publish_no_clobber(&stage, &identity, &output, &AtomicBool::new(false)).is_err());
        assert!(!real.join("inner").join("out.jxl").exists());
        assert!(actual.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
