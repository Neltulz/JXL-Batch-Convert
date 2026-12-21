//! Narrow Windows inventory. Parent handles remain open across enumeration.
//! Reviewed file handles deny write and rename until disposition is set.
use super::{details, Failure, Item, Outcome};
use crate::{
    output_commit::journal_io::{actual_path, LockedDirectory},
    source_identity::{fingerprint, SourceIdentity},
};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io,
    mem::{size_of, zeroed},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle,
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_GENERIC_READ, FILE_SHARE_READ,
};

#[derive(PartialEq, Eq)]
pub(super) enum Identity {
    Directory(u32, u64),
    Record(SourceIdentity),
    Retained,
}

pub(super) type Snapshot = BTreeMap<PathBuf, Identity>;

#[derive(Default)]
pub(super) struct Inventory {
    pub snapshot: Snapshot,
    pub items: Vec<Item>,
    pub retained: Vec<PathBuf>,
    targets: Vec<(PathBuf, File)>,
    containers: Vec<File>,
    display_bytes: usize,
}

const MAX_ITEMS: usize = 100_000;
const MAX_BYTES: usize = 64 * 1024 * 1024;

fn root_record(name: &str) -> Option<&'static str> {
    if name == "batch-queue.json" {
        Some("Queue checkpoint")
    } else if name
        .strip_prefix("batch-queue.json.archived-")
        .and_then(|id| id.strip_suffix(".json"))
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id))
    {
        Some("Archived queue")
    } else if name
        .strip_prefix("batch-queue.json.")
        .and_then(|rest| rest.strip_suffix(".tmp"))
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(pid, seq)| {
            pid.parse::<u32>().is_ok_and(|v| v.to_string() == pid)
                && seq.parse::<u64>().is_ok_and(|v| v.to_string() == seq)
        })
    {
        Some("Temporary checkpoint")
    } else if crate::history_visibility::is_marker_name(name) {
        Some("History marker")
    } else {
        None
    }
}

fn container(name: &str) -> Option<&'static str> {
    match name {
        "batch-journal" => Some("Batch journal"),
        "batch-scratch" => Some("Batch scratch"),
        "original-actions" => Some("Original actions"),
        "recycle-actions" => Some("Recycle actions"),
        "move-actions" => Some("Move actions"),
        _ => None,
    }
}

fn open(path: &Path, delete: bool) -> io::Result<(File, BY_HANDLE_FILE_INFORMATION)> {
    let file = OpenOptions::new()
        .access_mode(FILE_GENERIC_READ | if delete { DELETE } else { 0 })
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info = unsafe { zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    crate::windows_cloud::validate(&file, info.dwFileAttributes)?;
    let actual = actual_path(&file)?;
    let plain = |p: &Path| p.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || info.dwVolumeSerialNumber == 0
        || (info.nFileIndexLow == 0 && info.nFileIndexHigh == 0)
        || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 && info.nNumberOfLinks != 1)
        || !plain(&actual).eq_ignore_ascii_case(&plain(path))
    {
        return Err(io::Error::other("Linked or ambiguous recovery item."));
    }
    Ok((file, info))
}

pub(super) fn scan(root: &Path, commit: bool, cancel: &AtomicBool) -> io::Result<Inventory> {
    let guard = LockedDirectory::open(root)?;
    let mut inventory = Inventory::default();
    let (volume, index) = guard.identity();
    inventory.snapshot.insert(
        root.into(),
        Identity::Directory(
            volume.parse().map_err(io::Error::other)?,
            index.parse().map_err(io::Error::other)?,
        ),
    );
    inventory.visit(root, None, 0, commit, cancel)?;
    Ok(inventory)
}

impl Inventory {
    fn visit(
        &mut self,
        parent: &Path,
        inherited: Option<&'static str>,
        depth: usize,
        commit: bool,
        cancel: &AtomicBool,
    ) -> io::Result<()> {
        if depth > 64 {
            return Err(io::Error::other(
                "Recovery directory nesting exceeds limit.",
            ));
        }
        for child in fs::read_dir(parent)? {
            if cancel.load(Ordering::Acquire) || self.snapshot.len() > MAX_ITEMS {
                return Err(io::Error::other(
                    "Recovery review exceeded the time or item limit.",
                ));
            }
            let child = child?;
            let name = child.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| io::Error::other("Invalid recovery name."))?;
            let top_folder = inherited.is_none() && container(name).is_some();
            let Some(category) = inherited
                .or_else(|| container(name))
                .or_else(|| root_record(name))
            else {
                // Bind exclusions to the review by name without inspecting or
                // traversing anything outside the recovery allowlist.
                if !matches!(
                    name,
                    "tauri-settings-v1.json"
                        | "tauri-settings-v1.lock"
                        | "batch-admission-v1.lock"
                        | "saved-for-later-v1"
                        | "recovered-provenance"
                        | "recovered-provenance-v1"
                        | "recovered-provenance-fresh-v1"
                        | "recovered-provenance-legacy-v1"
                ) {
                    let path = child.path();
                    self.display_bytes += path.as_os_str().len();
                    if self.display_bytes > MAX_BYTES {
                        return Err(io::Error::other(
                            "Recovery review exceeds the display limit.",
                        ));
                    }
                    self.snapshot.insert(path.clone(), Identity::Retained);
                    self.retained.push(path);
                }
                continue;
            };
            let path = child.path();
            if path.parent() != Some(parent) || name.contains(':') || name.ends_with([' ', '.']) {
                return Err(io::Error::other("Ambiguous recovery name."));
            }
            let (mut file, info) = open(&path, commit && !top_folder)
                .map_err(|e| io::Error::other(format!("{} — {e}", path.display())))?;
            let directory = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
            if inherited.is_none() && directory != top_folder {
                return Err(io::Error::other("Unexpected recovery item type."));
            }
            let mut detail = details::Details::default();
            let mut bytes = 0;
            if directory {
                let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
                self.snapshot.insert(
                    path.clone(),
                    Identity::Directory(info.dwVolumeSerialNumber, index),
                );
                self.visit(&path, Some(category), depth + 1, commit, cancel)?;
                // Keep the application's fixed storage directories in place.
                if top_folder {
                    self.containers.push(file);
                    continue;
                }
            } else {
                let identity = fingerprint(&file, cancel)?;
                bytes = identity.size;
                self.snapshot
                    .insert(path.clone(), Identity::Record(identity));
                let queue = inherited.is_none() && !crate::history_visibility::is_marker_name(name);
                if !commit && (queue || name.ends_with(".json")) {
                    detail = details::read(&mut file, bytes, queue)?;
                }
            }
            if commit {
                self.targets.push((path, file));
            } else {
                self.display_bytes += path.as_os_str().len()
                    + detail
                        .entries
                        .iter()
                        .map(|e| e.path.len() + 64)
                        .sum::<usize>();
                if self.display_bytes > MAX_BYTES {
                    return Err(io::Error::other(
                        "Recovery review exceeds the display limit.",
                    ));
                }
                self.items.push(Item {
                    path,
                    category,
                    bytes,
                    directory,
                    entries: detail.entries,
                    warning: detail.warning,
                });
            }
        }
        Ok(())
    }

    pub(super) fn dispose(self) -> Outcome {
        let mut result = Outcome::default();
        // Postorder, with each child closed before its parent. The kernel
        // refuses nonempty directories, including new, unreviewed children.
        for (path, file) in self.targets {
            let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
            let ok = unsafe {
                SetFileInformationByHandle(
                    file.as_raw_handle() as _,
                    FileDispositionInfo,
                    &info as *const _ as _,
                    size_of::<FILE_DISPOSITION_INFO>() as u32,
                )
            };
            if ok == 0 {
                result.failures.push(Failure {
                    path,
                    error: io::Error::last_os_error().to_string(),
                });
            } else {
                result.deleted += 1;
            }
            drop(file);
        }
        result
    }
}
