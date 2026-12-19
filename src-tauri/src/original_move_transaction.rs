//! Private same-volume move experiment; never invoked by IPC. A synced intent
//! precedes an identity-checked, no-clobber handle rename. Recovery and parent
//! directory power-loss durability are not yet implemented; failures after a
//! rename require review and must never be retried automatically.
use crate::{
    output_commit::{journal_io::LockedDirectory, CommitReceipt},
    source_identity::{fingerprint, same_verified_output, SourceIdentity},
};
use serde::Serialize;
use std::{
    fs::OpenOptions,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ActionRecord<'a> {
    version: u8,
    id: &'a str,
    source: &'a Path,
    destination: &'a Path,
    output: &'a Path,
    source_identity: &'a SourceIdentity,
    output_identity: &'a SourceIdentity,
    phase: &'a str,
}

#[cfg(not(windows))]
pub fn move_from_receipt(
    _: &CommitReceipt,
    _: &Path,
    _: &Path,
    _: &AtomicBool,
) -> io::Result<PathBuf> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Windows required",
    ))
}

#[cfg(windows)]
pub fn move_from_receipt(
    receipt: &CommitReceipt,
    destination: &Path,
    journal_dir: &Path,
    cancel: &AtomicBool,
) -> io::Result<PathBuf> {
    move_from_receipt_observed(receipt, destination, journal_dir, cancel, |_| Ok(()))
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MovePoint {
    BeforeRename,
    AfterRename,
}

#[cfg(windows)]
pub(crate) fn move_from_receipt_observed(
    receipt: &CommitReceipt,
    destination: &Path,
    journal_dir: &Path,
    cancel: &AtomicBool,
    mut observe: impl FnMut(MovePoint) -> io::Result<()>,
) -> io::Result<PathBuf> {
    use std::{
        ffi::OsStr,
        fs::File,
        mem::{offset_of, size_of},
        os::windows::{
            ffi::{OsStrExt, OsStringExt},
            fs::OpenOptionsExt,
            io::AsRawHandle,
        },
        ptr,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileRenameInfo, GetFinalPathNameByHandleW, SetFileInformationByHandle, DELETE,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_RENAME_INFO, FILE_SHARE_READ,
    };
    fn open_guarded(path: &Path, access: u32, cancel: &AtomicBool) -> io::Result<File> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "Move cancelled"));
            }
            match OpenOptions::new().read(true).access_mode(access).share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path) {
                Ok(file) => return Ok(file),
                Err(error) if matches!(error.raw_os_error(), Some(32 | 33)) && std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                Err(error) => return Err(error),
            }
        }
    }
    fn invalid(message: &str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, message)
    }
    fn norm(path: &Path) -> io::Result<String> {
        let s = path
            .to_str()
            .ok_or_else(|| invalid("Non-Unicode path"))?
            .replace('/', "\\");
        Ok(s.strip_prefix(r"\\?\").unwrap_or(&s).to_ascii_lowercase())
    }
    fn final_path(file: &File) -> io::Result<PathBuf> {
        let mut data = vec![0u16; 32768];
        let n = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle() as _,
                data.as_mut_ptr(),
                data.len() as u32,
                0,
            )
        };
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        if n as usize >= data.len() {
            return Err(invalid("Path too long"));
        }
        data.truncate(n as usize);
        Ok(std::ffi::OsString::from_wide(&data).into())
    }
    let source = receipt.source_path();
    let output = &receipt.destination;
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "Move cancelled"));
    }
    if !source.is_absolute()
        || !output.is_absolute()
        || !destination.is_absolute()
        || !journal_dir.is_absolute()
        || norm(source)? == norm(destination)?
        || norm(source)? == norm(output)?
        || norm(destination)? == norm(output)?
    {
        return Err(invalid("Invalid or conflicting move paths"));
    }
    if receipt.intent_path.parent() != Some(journal_dir) {
        return Err(invalid("Action journal does not match conversion journal"));
    }
    let name = destination
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| invalid("Invalid destination"))?;
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.encode_utf16().count() > 255
        || name
            .chars()
            .any(|c| c <= '\u{1f}' || "<>:\"/\\|?*".contains(c))
    {
        return Err(invalid("Invalid destination name"));
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    if matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    {
        return Err(invalid("Reserved destination name"));
    }
    let _source_parent = LockedDirectory::open(
        source
            .parent()
            .ok_or_else(|| invalid("Missing source parent"))?,
    )?;
    let destination_parent = LockedDirectory::open(
        destination
            .parent()
            .ok_or_else(|| invalid("Missing destination parent"))?,
    )?;
    let _output_parent = LockedDirectory::open(
        output
            .parent()
            .ok_or_else(|| invalid("Missing output parent"))?,
    )?;
    let journal = LockedDirectory::open(journal_dir)?;
    let source_file = open_guarded(source, FILE_GENERIC_READ | DELETE, cancel)?;
    let output_file = open_guarded(output, FILE_GENERIC_READ, cancel)?;
    if norm(&final_path(&source_file)?)? != norm(source)?
        || norm(&final_path(&output_file)?)? != norm(output)?
    {
        return Err(invalid("Path identity is uncertain"));
    }
    let source_identity = fingerprint(&source_file, cancel)?;
    let output_identity = fingerprint(&output_file, cancel)?;
    if source_identity != *receipt.source_identity()
        || !same_verified_output(&output_identity, receipt.output_identity())
        || source_identity.device != destination_parent.identity().0
        || (source_identity.device == output_identity.device
            && source_identity.inode == output_identity.inode)
    {
        return Err(invalid("Source, output or volume identity mismatch"));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let intent_path = journal_dir.join(format!("{id}.move-intent.json"));
    let mut intent = journal.create_new(&intent_path)?;
    let record = ActionRecord {
        version: 1,
        id: &id,
        source,
        destination,
        output,
        source_identity: &source_identity,
        output_identity: &output_identity,
        phase: "intent",
    };
    intent.write_all(&serde_json::to_vec(&record).map_err(io::Error::other)?)?;
    intent.sync_all()?;
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Move cancelled; intent retained",
        ));
    }
    observe(MovePoint::BeforeRename)?;
    let absolute = format!(
        r"\\?\{}",
        destination
            .to_str()
            .unwrap()
            .strip_prefix(r"\\?\")
            .unwrap_or(destination.to_str().unwrap())
    );
    let name: Vec<u16> = OsStr::new(&absolute).encode_wide().collect();
    // Leave a UTF-16 terminator in the zeroed buffer, while keeping
    // FileNameLength equal to the length of the actual name.
    let bytes = offset_of!(FILE_RENAME_INFO, FileName) + (name.len() + 1) * 2;
    let mut buffer = vec![0u64; bytes.div_ceil(size_of::<u64>())];
    let info = buffer.as_mut_ptr() as *mut FILE_RENAME_INFO;
    unsafe {
        (*info).Anonymous.ReplaceIfExists = 0;
        (*info).RootDirectory = ptr::null_mut();
        (*info).FileNameLength = (name.len() * 2) as u32;
        ptr::copy_nonoverlapping(name.as_ptr(), (*info).FileName.as_mut_ptr(), name.len());
        if SetFileInformationByHandle(
            source_file.as_raw_handle() as _,
            FileRenameInfo,
            info as _,
            bytes as u32,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    receipt.mutation_possible.store(true, std::sync::atomic::Ordering::Release);
    observe(MovePoint::AfterRename).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "Move may have completed; review {}: {e}",
                intent_path.display()
            ),
        )
    })?;
    let after = fingerprint(&source_file, &AtomicBool::new(false)).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "Move may have completed; review {}: {e}",
                intent_path.display()
            ),
        )
    })?;
    if !same_verified_output(&source_identity, &after)
        || norm(&final_path(&source_file)?)? != norm(destination)?
        || !same_verified_output(
            &fingerprint(&output_file, &AtomicBool::new(false))?,
            &output_identity,
        )
    {
        return Err(io::Error::other(format!(
            "Move may have completed; review {}",
            intent_path.display()
        )));
    }
    let completion = (|| -> io::Result<()> {
        let completion_path = journal_dir.join(format!("{id}.move-complete.json"));
        let mut complete = journal.create_new(&completion_path)?;
        let record = ActionRecord {
            version: 1,
            id: &id,
            source,
            destination,
            output,
            source_identity: &source_identity,
            output_identity: &output_identity,
            phase: "complete",
        };
        complete.write_all(&serde_json::to_vec(&record).map_err(io::Error::other)?)?;
        complete.sync_all()
    })();
    completion.map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "Move completed but completion record failed; review {}: {e}",
                intent_path.display()
            ),
        )
    })?;
    Ok(intent_path)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{
        output_commit::commit_png, output_transaction::StagedOutput,
        pixel_conversion::ConvertedStage, source_identity::SourceSnapshot,
    };
    use std::fs;
    fn fixture() -> (PathBuf, CommitReceipt) {
        let root = std::env::temp_dir().join(format!("jxl-action-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"original").unwrap();
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        fs::write(stage.path(), b"verified image").unwrap();
        let verified = stage
            .capture_after_encoding(&AtomicBool::new(false))
            .unwrap();
        let source_snapshot = SourceSnapshot::capture(&source, &AtomicBool::new(false)).unwrap();
        let converted = ConvertedStage::fixture(stage, verified, source.clone(), source_snapshot);
        let receipt = commit_png(
            converted,
            &source,
            &root.join("output.jxl"),
            &AtomicBool::new(false),
        )
        .unwrap();
        (root, receipt)
    }
    #[test]
    fn moves_verified_source_without_overwriting() {
        let (root, receipt) = fixture();
        let destination = root.join("moved.png");
        let intent = move_from_receipt(
            &receipt,
            &destination,
            &root.join("journal"),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(intent.exists());
        assert!(!root.join("source.png").exists());
        assert_eq!(fs::read(destination).unwrap(), b"original");
        assert_eq!(
            fs::read(root.join("output.jxl")).unwrap(),
            b"verified image"
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn move_allows_concurrent_readers_without_allowing_writers() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_SHARE_DELETE};
        let (root, receipt) = fixture();
        let source_reader = OpenOptions::new().read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(receipt.source_path()).unwrap();
        let output_reader = OpenOptions::new().read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&receipt.destination).unwrap();
        move_from_receipt(&receipt, &root.join("moved.png"), &root.join("journal"), &AtomicBool::new(false)).unwrap();
        assert_eq!(fs::read(root.join("moved.png")).unwrap(), b"original");
        drop((source_reader, output_reader));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn move_retries_a_short_lived_exclusive_lock() {
        use std::os::windows::fs::OpenOptionsExt;
        let (root, receipt) = fixture();
        let lock = OpenOptions::new().read(true).share_mode(0).open(receipt.source_path()).unwrap();
        let release = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(350)); drop(lock); });
        let result = move_from_receipt(&receipt, &root.join("moved.png"), &root.join("journal"), &AtomicBool::new(false));
        release.join().unwrap();
        result.unwrap();
        assert_eq!(fs::read(root.join("moved.png")).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn occupied_destination_or_changed_output_preserves_original() {
        let (root, receipt) = fixture();
        let destination = root.join("moved.png");
        fs::write(&destination, b"existing").unwrap();
        assert!(move_from_receipt(
            &receipt,
            &destination,
            &root.join("journal"),
            &AtomicBool::new(false)
        )
        .is_err());
        assert_eq!(fs::read(root.join("source.png")).unwrap(), b"original");
        assert_eq!(fs::read(&destination).unwrap(), b"existing");
        fs::write(root.join("output.jxl"), b"changed").unwrap();
        assert!(move_from_receipt(
            &receipt,
            &root.join("other.png"),
            &root.join("journal"),
            &AtomicBool::new(false)
        )
        .is_err());
        assert_eq!(fs::read(root.join("source.png")).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn reserved_and_long_destination_names_are_rejected() {
        let (root, receipt) = fixture();
        for name in [
            "NUL.png".to_string(),
            "com1.png".to_string(),
            format!("{}.png", "x".repeat(252)),
        ] {
            assert!(move_from_receipt(
                &receipt,
                &root.join(name),
                &root.join("journal"),
                &AtomicBool::new(false)
            )
            .is_err());
            assert_eq!(fs::read(root.join("source.png")).unwrap(), b"original");
        }
        fs::remove_dir_all(root).unwrap();
    }
}
