//! Keep exclusive custody of the old file until rollback or re-verification.
//! Both moves are handle-based and refuse to replace a raced-in file.
use super::*;
use crate::output_collision::Replacement;
use windows_sys::Win32::Storage::FileSystem::{FileDispositionInfo, FILE_DISPOSITION_INFO};

pub(super) struct Displaced<'a> {
    file: File,
    plan: &'a Replacement,
}

pub(super) fn displace<'a>(
    destination: &Path,
    plan: &'a Replacement,
    cancel: &AtomicBool,
) -> io::Result<Displaced<'a>> {
    if plan.backup.parent() != destination.parent() {
        return Err(invalid("Backup must be beside the destination"));
    }
    checked_name(
        plan.backup
            .file_name()
            .ok_or_else(|| invalid("Missing backup name"))?,
        ".jxl",
    )?;
    let file = OpenOptions::new()
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(destination)?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.nNumberOfLinks != 1
        || file.metadata()?.permissions().readonly()
        || normalized(&final_path(&file)?)? != normalized(destination)?
        || fingerprint(&file, cancel)? != plan.identity
    {
        return Err(invalid("Existing output changed or is unsafe to replace"));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Publication cancelled",
        ));
    }
    rename_no_replace(&file, &plan.backup)?;
    Ok(Displaced { file, plan })
}

impl Displaced<'_> {
    pub(super) fn restore(self, destination: &Path) -> io::Result<()> {
        rename_no_replace(&self.file, destination).map_err(|e| {
            io::Error::other(format!(
                "Could not restore old output. Review {}: {e}",
                self.plan.backup.display()
            ))
        })
    }

    pub(super) fn finish(self) -> io::Result<()> {
        if self.plan.overwrite {
            let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
            if unsafe {
                SetFileInformationByHandle(
                    self.file.as_raw_handle() as _,
                    FileDispositionInfo,
                    &disposition as *const _ as _,
                    size_of::<FILE_DISPOSITION_INFO>() as u32,
                )
            } == 0
            {
                return Err(io::Error::other(format!(
                    "Output published. Old output retained at {}: {}",
                    self.plan.backup.display(),
                    io::Error::last_os_error()
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rollback_restores_only_into_an_empty_destination() {
        for occupied in [false, true] {
            let root = std::env::temp_dir().join(format!("jxl-rollback-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let destination = root.join("file.jxl");
            let backup = root.join("file.old.jxl");
            fs::write(&destination, b"old").unwrap();
            let cancel = AtomicBool::new(false);
            let plan = Replacement {
                identity: crate::source_identity::SourceSnapshot::capture_output(
                    &destination,
                    &cancel,
                )
                .unwrap()
                .identity,
                backup: backup.clone(),
                overwrite: true,
            };
            let old = displace(&destination, &plan, &cancel).unwrap();
            if occupied {
                fs::write(&destination, b"external").unwrap();
            }
            assert_eq!(old.restore(&destination).is_err(), occupied);
            if occupied {
                assert_eq!(fs::read(backup).unwrap(), b"old");
                assert_eq!(fs::read(destination).unwrap(), b"external");
            } else {
                assert!(!backup.exists());
                assert_eq!(fs::read(destination).unwrap(), b"old");
            }
            fs::remove_dir_all(root).unwrap();
        }
    }
}
