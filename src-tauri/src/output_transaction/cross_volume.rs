//! Copy a verified JXL, never the source image, to destination-drive staging.
use super::{drive_root, invalid, DriveStageBatch, StagedOutput, VerifiedStage};
use crate::source_identity::{fingerprint, same_verified_output};
use std::{
    fs::OpenOptions,
    io::{self, Read, Seek},
    os::windows::fs::OpenOptionsExt,
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};

impl StagedOutput {
    /// Called only after all conversions have reached the publication barrier.
    pub(crate) fn transfer_for_publication(
        self,
        verified: VerifiedStage,
        cancel: &AtomicBool,
    ) -> io::Result<(Self, VerifiedStage)> {
        self.transfer_with(verified, cancel, |_| Ok(()))
    }

    fn transfer_with(
        self,
        verified: VerifiedStage,
        cancel: &AtomicBool,
        mut after_chunk: impl FnMut(&std::path::Path) -> io::Result<()>,
    ) -> io::Result<(Self, VerifiedStage)> {
        let Some(bound) = self.publication.as_ref() else {
            return Ok((self, verified));
        };
        if drive_root(self.path())? == drive_root(&bound.destination)? {
            return Ok((self, verified));
        }
        let destination = bound.destination.clone();
        let journal = self
            .journal_path()
            .parent()
            .ok_or_else(|| invalid("Missing stage journal"))?
            .to_owned();
        let _directories = self.lock_publication_directories(&destination, ".jxl")?;
        verified.assert_unchanged(cancel)?;
        let mut input = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path())?;
        let expected = verified.identity().clone();
        if !same_verified_output(&fingerprint(&input, cancel)?, &expected) {
            return Err(invalid("JXL stage changed before transfer"));
        }
        input.rewind()?;
        let mut workspace =
            DriveStageBatch::create(&destination.join("jxl-transfer-placeholder.jxl"))?;
        let mut stage = workspace.create_stage(&destination, &journal)?;
        workspace.track_jxl(&mut stage);
        let mut writer = stage.begin_stream(expected.size, cancel)?;
        let mut buffer = vec![0u8; 256 * 1024];
        let mut copied = 0u64;
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Transfer cancelled",
                ));
            }
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            copied = copied
                .checked_add(count as u64)
                .ok_or_else(|| invalid("Transfer size overflow"))?;
            writer.write_chunk(&buffer[..count], cancel)?;
            after_chunk(stage.path())?;
        }
        writer.finish(cancel)?;
        if copied != expected.size
            || !same_verified_output(&fingerprint(&input, cancel)?, &expected)
        {
            return Err(invalid("JXL stage changed during transfer"));
        }
        verified.assert_unchanged(cancel)?;
        stage.transfer_workspace = Some(std::sync::Arc::new(workspace));
        let transferred = stage.capture_after_encoding(cancel)?;
        if transferred.identity().size != expected.size
            || transferred.identity().sha256 != expected.sha256
        {
            return Err(invalid("Transferred JXL did not match the verified output"));
        }
        stage.remember_verified(transferred.identity());
        Ok((stage, transferred))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    #[test]
    fn transfers_verified_output_between_drives_and_publishes_without_touching_source() {
        let source_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("cross-volume-test-{}", uuid::Uuid::new_v4()));
        let destination_root =
            std::env::temp_dir().join(format!("jxl-cross-volume-test-{}", uuid::Uuid::new_v4()));
        if drive_root(&source_root).unwrap() == drive_root(&destination_root).unwrap() {
            eprintln!("Cross-drive fixture unavailable: both locations are on the same drive");
            return;
        }
        fs::create_dir(&source_root).unwrap();
        fs::create_dir(&destination_root).unwrap();
        let source = source_root.join("source.png");
        fs::write(&source, b"original").unwrap();
        let journal = source_root.join("journal");
        let mut source_workspace = DriveStageBatch::create(&source).unwrap();
        let mut interrupted = source_workspace
            .create_stage(&destination_root, &journal)
            .unwrap();
        source_workspace.track_jxl(&mut interrupted);
        interrupted
            .write_bounded(b"encoded data", 1024, &AtomicBool::new(false))
            .unwrap();
        let checked = interrupted
            .capture_after_encoding(&AtomicBool::new(false))
            .unwrap();
        interrupted.remember_verified(checked.identity());
        let mut interrupted_path = None;
        assert!(interrupted
            .transfer_with(checked, &AtomicBool::new(false), |path| {
                interrupted_path = Some(path.to_owned());
                Err(io::Error::other("simulated transfer failure"))
            })
            .is_err());
        assert!(!interrupted_path.unwrap().exists());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        let mut abandoned = source_workspace
            .create_stage(&destination_root, &journal)
            .unwrap();
        source_workspace.track_jxl(&mut abandoned);
        abandoned
            .write_bounded(b"partial test", 1024, &AtomicBool::new(false))
            .unwrap();
        let checked = abandoned
            .capture_after_encoding(&AtomicBool::new(false))
            .unwrap();
        abandoned.remember_verified(checked.identity());
        let (abandoned, held) = abandoned
            .transfer_for_publication(checked, &AtomicBool::new(false))
            .unwrap();
        let abandoned_path = abandoned.path().to_owned();
        drop(abandoned);
        assert!(abandoned_path.exists());
        drop(held);
        assert!(!abandoned_path.exists());
        let mut stage = source_workspace
            .create_stage(&destination_root, &journal)
            .unwrap();
        source_workspace.track_jxl(&mut stage);
        stage
            .write_bounded(b"verified JXL bytes", 1024, &AtomicBool::new(false))
            .unwrap();
        let original_stage = stage.path().to_owned();
        let verified = stage
            .capture_after_encoding(&AtomicBool::new(false))
            .unwrap();
        stage.remember_verified(verified.identity());
        let (transferred, checked) = stage
            .transfer_for_publication(verified, &AtomicBool::new(false))
            .unwrap();
        let destination_stage = transferred.path().to_owned();
        assert_eq!(
            drive_root(&destination_stage).unwrap(),
            drive_root(&destination_root).unwrap()
        );
        assert!(original_stage.exists());
        let identity = checked.identity().clone();
        drop(checked);
        let output = destination_root.join("output.jxl");
        crate::output_publish::publish_no_clobber(
            &transferred,
            &identity,
            &output,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(fs::read(&output).unwrap(), b"verified JXL bytes");
        assert_eq!(fs::read(&source).unwrap(), b"original");
        drop(transferred);
        drop(source_workspace);
        assert!(!destination_stage.exists());
        assert!(!original_stage.exists());
        fs::remove_dir_all(source_root).unwrap();
        fs::remove_dir_all(destination_root).unwrap();
    }
}
