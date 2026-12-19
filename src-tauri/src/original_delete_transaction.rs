//! Private, identity-checked permanent delete transaction. No IPC.
//! Intent/completion records are review-only and never resume deletion. Parent
//! directory durability after power loss and mapped-writer exclusion are not
//! proven; this must not be exposed until those and user-consent flows are reviewed.
use crate::{
    output_commit::{journal_io::LockedDirectory, CommitReceipt},
    source_identity::{fingerprint, same_verified_output, SourceIdentity},
};
use serde::Serialize;
use std::os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle};
use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, GetFileInformationByHandle, GetFinalPathNameByHandleW,
    SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, DELETE, FILE_DISPOSITION_INFO,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
};
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Record<'a> {
    version: u8,
    id: &'a str,
    phase: &'static str,
    source: &'a Path,
    output: &'a Path,
    source_identity: &'a SourceIdentity,
    output_identity: &'a SourceIdentity,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeletePoint {
    BeforeDisposition,
    AfterDisposition,
}
fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn norm(p: &Path) -> io::Result<String> {
    let s = p
        .to_str()
        .ok_or_else(|| invalid("Non-Unicode path"))?
        .replace('/', "\\");
    Ok(s.strip_prefix(r"\\?\").unwrap_or(&s).to_lowercase())
}
fn final_path(file: &fs::File) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle() as _,
            buf.as_mut_ptr(),
            buf.len() as u32,
            0,
        )
    };
    if n == 0 {
        return Err(io::Error::last_os_error());
    }
    if n as usize >= buf.len() {
        return Err(invalid("Resolved path too long"));
    }
    buf.truncate(n as usize);
    Ok(PathBuf::from(OsString::from_wide(&buf)))
}
/// Receipt must already be tied to explicit delete eligibility by the caller.
/// No path from a journal is trusted as action authority.
pub(crate) fn delete_observed(
    receipt: &CommitReceipt,
    journal: &Path,
    cancel: &AtomicBool,
    mut hook: impl FnMut(DeletePoint) -> io::Result<()>,
) -> io::Result<PathBuf> {
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Delete cancelled",
        ));
    }
    let source = receipt.source_path();
    let output = &receipt.destination;
    if !source.is_absolute()
        || !output.is_absolute()
        || !journal.is_absolute()
        || norm(source)? == norm(output)?
        || receipt.intent_path.parent() != Some(journal)
    {
        return Err(invalid("Invalid delete request"));
    }
    let _source_parent = LockedDirectory::open(
        source
            .parent()
            .ok_or_else(|| invalid("Missing source parent"))?,
    )?;
    let _output_parent = LockedDirectory::open(
        output
            .parent()
            .ok_or_else(|| invalid("Missing output parent"))?,
    )?;
    let dir = LockedDirectory::open(journal)?;
    let source_file = OpenOptions::new()
        .read(true)
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(source)?;
    let output_file = OpenOptions::new()
        .read(true)
        .access_mode(FILE_GENERIC_READ)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(output)?;
    if norm(&final_path(&source_file)?)? != norm(source)?
        || norm(&final_path(&output_file)?)? != norm(output)?
    {
        return Err(invalid("Path identity is uncertain"));
    }
    let s = fingerprint(&source_file, cancel)?;
    let o = fingerprint(&output_file, cancel)?;
    if &s != receipt.source_identity()
        || !same_verified_output(&o, receipt.output_identity())
        || (s.device == o.device && s.inode == o.inode)
    {
        return Err(invalid("Source or output identity changed"));
    }
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(source_file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.nNumberOfLinks != 1 {
        return Err(invalid("Source has multiple links"));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let intent = journal.join(format!("{id}.delete-intent.json"));
    let mut record = dir.create_new(&intent)?;
    record.write_all(
        &serde_json::to_vec(&Record {
            version: 1,
            id: &id,
            phase: "intent",
            source,
            output,
            source_identity: &s,
            output_identity: &o,
        })
        .map_err(io::Error::other)?,
    )?;
    record.sync_all()?;
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Delete cancelled; intent retained",
        ));
    }
    hook(DeletePoint::BeforeDisposition)?;
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    let ok = unsafe {
        SetFileInformationByHandle(
            source_file.as_raw_handle() as _,
            FileDispositionInfo,
            &disposition as *const _ as _,
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    receipt.mutation_possible.store(true, std::sync::atomic::Ordering::Release);
    hook(DeletePoint::AfterDisposition).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "Delete may have completed; review {}: {e}",
                intent.display()
            ),
        )
    })?;
    drop(source_file);
    match fs::symlink_metadata(source) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        _ => {
            return Err(io::Error::other(format!(
                "Delete outcome uncertain; review {}",
                intent.display()
            )))
        }
    }
    let final_output = fingerprint(&output_file, &AtomicBool::new(false)).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "Delete may have completed; review {}: {error}",
                intent.display()
            ),
        )
    })?;
    if !same_verified_output(&final_output, &o) {
        return Err(io::Error::other(format!(
            "Output changed; review {}",
            intent.display()
        )));
    }
    let complete = journal.join(format!("{id}.delete-complete.json"));
    let mut file = dir.create_new(&complete).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("Delete completed; review {}: {e}", intent.display()),
        )
    })?;
    file.write_all(
        &serde_json::to_vec(&Record {
            version: 1,
            id: &id,
            phase: "complete",
            source,
            output,
            source_identity: &s,
            output_identity: &o,
        })
        .map_err(io::Error::other)?,
    )
    .and_then(|_| file.sync_all())
    .map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("Delete completed; review {}: {e}", intent.display()),
        )
    })?;
    Ok(intent)
}
