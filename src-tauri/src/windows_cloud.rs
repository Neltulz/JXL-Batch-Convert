//! Windows Cloud Files placeholders do not redirect path resolution. Only the
//! documented CLOUD family is accepted, never arbitrary non-symlink tags.
use std::{
    fs::{File, OpenOptions},
    io,
    mem::{size_of, zeroed},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows_sys::Win32::Storage::FileSystem::{
    FileAttributeTagInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_PINNED, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
    FILE_ATTRIBUTE_UNPINNED, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES,
};

fn is_cloud_tag(tag: u32) -> bool {
    // winnt.h IO_REPARSE_TAG_CLOUD and CLOUD_1 through CLOUD_F.
    tag & !0x0000_f000 == 0x9000_001a
}

fn check_tag(attributes: u32, tag: u32) -> io::Result<()> {
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 || !is_cloud_tag(tag) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Symbolic links, junctions and unknown reparse points are not accepted",
        ));
    }
    check_residency(attributes)
}

pub(crate) fn needs_data(attributes: u32) -> bool {
    // On directories recall flags describe incomplete enumeration, not the
    // residency of an individual child. Check each file independently.
    attributes & FILE_ATTRIBUTE_DIRECTORY == 0
        && attributes
            & (FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                | FILE_ATTRIBUTE_RECALL_ON_OPEN)
            != 0
}

fn check_residency(attributes: u32) -> io::Result<()> {
    if needs_data(attributes) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Make this cloud file available offline before converting it",
        ));
    }
    Ok(())
}

fn tag_info(file: &File) -> io::Result<FILE_ATTRIBUTE_TAG_INFO> {
    let mut info: FILE_ATTRIBUTE_TAG_INFO = unsafe { zeroed() };
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle() as _,
            FileAttributeTagInfo,
            &mut info as *mut _ as _,
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(info)
}

/// The caller has opened this exact object with OPEN_REPARSE_POINT.
pub(crate) fn validate(file: &File, attributes: u32) -> io::Result<()> {
    check_residency(attributes)?;
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        let info = tag_info(file)?;
        check_tag(info.FileAttributes, info.ReparseTag)?;
    }
    Ok(())
}

fn open_attributes(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// Advisory discovery only. Consumers validate their own pinned handles.
pub(crate) fn check_component(path: &Path, attributes: u32) -> io::Result<()> {
    check_residency(attributes)?;
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        return Ok(());
    }
    let info = tag_info(&open_attributes(path)?)?;
    check_tag(info.FileAttributes, info.ReparseTag)
}

/// Metadata-only use. Never interpret recall flags or pin hints alone as
/// evidence that the file belongs to a Windows Cloud Files provider.
pub(crate) fn validate_catalog_file(file: &File, attributes: u32) -> io::Result<()> {
    if !needs_data(attributes) {
        return validate(file, attributes);
    }
    let info = tag_info(file)?;
    if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 && !is_cloud_tag(info.ReparseTag) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Online-only file is not a supported Windows Cloud Files placeholder",
        ));
    }
    // Compatibility mode can mask the CLOUD tag. Require the Cloud Files
    // platform to confirm the exact no-follow handle, even for visible tags.
    use windows_sys::Win32::Storage::CloudFilters::{
        CfGetPlaceholderInfo, CF_PLACEHOLDER_BASIC_INFO, CF_PLACEHOLDER_INFO_BASIC,
        CF_PLACEHOLDER_MAX_FILE_IDENTITY_LENGTH,
    };
    const LENGTH: usize =
        size_of::<CF_PLACEHOLDER_BASIC_INFO>() + CF_PLACEHOLDER_MAX_FILE_IDENTITY_LENGTH as usize;
    let mut buffer = [0u64; LENGTH.div_ceil(8)];
    let hr = unsafe {
        CfGetPlaceholderInfo(
            file.as_raw_handle(),
            CF_PLACEHOLDER_INFO_BASIC,
            buffer.as_mut_ptr().cast(),
            LENGTH as u32,
            std::ptr::null_mut(),
        )
    };
    if hr < 0 {
        return Err(cloud_error(hr));
    }
    Ok(())
}

fn cloud_error(hr: i32) -> io::Error {
    if hr as u32 >> 16 == 0x8007 {
        io::Error::from_raw_os_error(hr & 0xffff)
    } else {
        io::Error::other(format!("Cloud Files operation failed (HRESULT {hr:#010x})"))
    }
}

pub(crate) fn check_catalog_file(path: &Path, attributes: u32) -> io::Result<()> {
    if !needs_data(attributes) {
        return check_component(path, attributes);
    }
    validate_catalog_file(&open_attributes(path)?, attributes)
}

const POLL: Duration = Duration::from_millis(25);

// Each entry charges the full logical length, even for partially cached files.
// Keep the charge until kernel completion, including delayed cancellation.
static ACTIVE: std::sync::Mutex<[Option<(u64, u64)>; 8]> = std::sync::Mutex::new([None; 8]);
struct Reservation(usize);

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() {
            active[self.0] = None;
        }
    }
}

fn reserve(parent: &Path, device: u64, size: u64, minimum_mib: u64) -> io::Result<Reservation> {
    let mut active = ACTIVE
        .lock()
        .map_err(|_| io::Error::other("Cloud budget unavailable"))?;
    let index = active.iter().position(Option::is_none).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            "Cloud downloads are still stopping",
        )
    })?;
    let required = minimum_mib
        .checked_mul(1024 * 1024)
        .and_then(|n| n.checked_add(size))
        .and_then(|n| {
            active
                .iter()
                .flatten()
                .filter(|(volume, _)| *volume == device)
                .try_fold(n, |total, (_, bytes)| total.checked_add(*bytes))
        })
        .ok_or_else(|| io::Error::other("Disk estimate overflow"))?;
    active[index] = Some((device, size));
    drop(active);
    let reservation = Reservation(index);
    if crate::resource_estimate::available_disk(parent)? < required {
        return Err(io::Error::other("Insufficient free disk space"));
    }
    Ok(reservation)
}

pub(crate) fn hydrate(
    file: File,
    cancel: &AtomicBool,
    parent: &Path,
    device: u64,
    size: u64,
    minimum_mib: u64,
    limit: Duration,
) -> io::Result<File> {
    use std::sync::{mpsc, Arc};
    let start = Instant::now();
    let stopped = || {
        if cancel.load(Ordering::Acquire) {
            Some(io::Error::new(
                io::ErrorKind::Interrupted,
                "Cloud download cancelled",
            ))
        } else if start.elapsed() >= limit {
            Some(io::Error::new(
                io::ErrorKind::TimedOut,
                "Cloud download timed out",
            ))
        } else {
            None
        }
    };
    if let Some(error) = stopped() {
        return Err(error);
    }
    let info = tag_info(&file)?;
    validate_catalog_file(&file, info.FileAttributes)?;
    if !needs_data(info.FileAttributes) {
        return Ok(file);
    }
    let reservation = reserve(parent, device, size, minimum_mib)?;
    if let Some(error) = stopped() {
        return Err(error);
    }
    let abort = Arc::new(AtomicBool::new(false));
    let worker_abort = abort.clone();
    let (send, recv) = mpsc::channel();
    std::thread::Builder::new()
        .name("cloud-hydration".into())
        .spawn(move || {
            let _reservation = reservation;
            let result = download(&file, &worker_abort).map(|_| file);
            let _ = send.send(result);
        })?;
    loop {
        if let Some(error) = stopped() {
            abort.store(true, Ordering::Release);
            // Normally the provider acknowledges cancellation immediately.
            // Otherwise the worker retains all kernel-owned state until done.
            let _ = recv.recv_timeout(Duration::from_millis(500));
            return Err(error);
        }
        match recv.recv_timeout(POLL) {
            Ok(result) => return stopped().map_or(result, Err),
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            Err(_) => return Err(io::Error::other("Cloud download worker stopped")),
        }
    }
}

fn download(file: &File, abort: &AtomicBool) -> io::Result<()> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_IO_PENDING, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::CloudFilters::{CfHydratePlaceholder, CF_HYDRATE_FLAG_NONE},
        System::{
            Threading::{CreateEventW, WaitForSingleObject},
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        },
    };
    let handle = file.as_raw_handle();
    let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    let event = unsafe { OwnedHandle::from_raw_handle(event) };
    let mut operation: OVERLAPPED = unsafe { zeroed() };
    operation.hEvent = event.as_raw_handle();
    if abort.load(Ordering::Acquire) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    // CF_EOF = -1. No pin-state, write, or dehydration operation is requested.
    let pending = &raw mut operation;
    let hr = unsafe { CfHydratePlaceholder(handle, 0, -1, CF_HYDRATE_FLAG_NONE, pending) };
    if hr >= 0 {
        return Ok(());
    }
    if hr as u32 != (0x8007_0000 | ERROR_IO_PENDING) {
        return Err(cloud_error(hr));
    }
    // No early returns while pending. CancelIoEx can race with completion and
    // does not itself release the kernel's reference to the OVERLAPPED.
    let wait_error = loop {
        if abort.load(Ordering::Acquire) {
            break Some(io::ErrorKind::Interrupted.into());
        }
        match unsafe { WaitForSingleObject(event.as_raw_handle(), POLL.as_millis() as u32) } {
            WAIT_TIMEOUT => continue,
            WAIT_OBJECT_0 => break None,
            _ => break Some(io::Error::last_os_error()),
        }
    };
    if wait_error.is_some() {
        unsafe {
            CancelIoEx(handle, pending);
        }
    }
    let mut count = 0;
    if unsafe { GetOverlappedResult(handle, pending, &mut count, 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    wait_error.map_or(Ok(()), Err)
}

// Cloud Files compatibility mode can hide the reparse tag while leaving
// PINNED/UNPINNED visible. These hints affect timing only, never authorization.
fn cloud_hint(path: &Path, attributes: u32) -> bool {
    attributes & (FILE_ATTRIBUTE_PINNED | FILE_ATTRIBUTE_UNPINNED) != 0
        || (attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            && check_component(path, attributes).is_ok())
}

// Initial tagging took about 2.6 seconds on a local Dropbox volume.
const SETTLE_AGE: Duration = Duration::from_secs(5);

/// A sync provider may tag a freshly copied file after creation, advancing
/// ChangeTime. Wait before binding the batch identity, never rebase it later.
pub(crate) fn settle_new_input(path: &Path, cancel: &AtomicBool) -> io::Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    let Some(age) = metadata.created().ok().and_then(|time| time.elapsed().ok()) else {
        return Ok(());
    };
    if age >= SETTLE_AGE {
        return Ok(());
    }
    if cloud_hint(path, metadata.file_attributes())
        || path.ancestors().skip(1).any(|dir| {
            std::fs::symlink_metadata(dir).is_ok_and(|m| cloud_hint(dir, m.file_attributes()))
        })
    {
        wait_for_settle(SETTLE_AGE - age, cancel)?;
    }
    Ok(())
}

fn wait_for_settle(delay: Duration, cancel: &AtomicBool) -> io::Result<()> {
    let start = Instant::now();
    while let Some(remaining) = delay.checked_sub(start.elapsed()) {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Source identity check cancelled",
            ));
        }
        std::thread::sleep(remaining.min(Duration::from_millis(25)));
    }
    Ok(())
}

#[cfg(test)]
#[path = "windows_cloud_batch_tests.rs"]
mod batch_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "run tests/cloud-files/run.ps1 with MSVC and the Windows SDK"]
    fn synthetic_provider() {
        use crate::source_identity::{
            catalog_identity_key, prepare_authorized_input, SourceSnapshot,
        };
        use std::{
            io::{BufRead, BufReader, Write},
            process::{Command, Stdio},
        };
        let timeout = Duration::from_secs(10);
        let mut child = Command::new(std::env::var_os("JXL_SYNTHETIC_PROVIDER").unwrap())
            .arg("--rust")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut commands = child.stdin.take().unwrap();
        let mut responses = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut response = || responses.next().unwrap().unwrap();
        let ready = response();
        let id = uuid::Uuid::parse_str(ready.strip_prefix("ready=").unwrap()).unwrap();
        let path = std::env::temp_dir()
            .join(format!("jxl-cf-{:X}", id.braced()))
            .join("generated.png");
        let flag = AtomicBool::new(false);
        let discovered = crate::catalog::discover(std::slice::from_ref(&path), &[]);
        assert!(discovered.errors.is_empty(), "{:?}", discovered.errors);
        assert_eq!(discovered.files.len(), 1);
        let path = &discovered.files[0].path;
        let key = catalog_identity_key(path).unwrap();
        let pin_flags = || {
            tag_info(&open_attributes(path).unwrap())
                .unwrap()
                .FileAttributes
                & (FILE_ATTRIBUTE_PINNED | FILE_ATTRIBUTE_UNPINNED)
        };
        let pins = pin_flags();
        assert!(SourceSnapshot::capture(path, &flag).is_err());
        assert!(SourceSnapshot::capture_output(path, &flag).is_err());
        let free = crate::resource_estimate::available_disk(path.parent().unwrap()).unwrap();
        assert_eq!(
            prepare_authorized_input(path, &flag, (free >> 20) + 1024, timeout)
                .unwrap_err()
                .to_string(),
            "Insufficient free disk space"
        );
        assert_eq!(
            prepare_authorized_input(path, &AtomicBool::new(true), 64, timeout)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        commands.write_all(b"d").unwrap();
        assert_eq!(response(), "pending");
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(500));
                flag.store(true, Ordering::Release);
            });
            assert_eq!(
                prepare_authorized_input(path, &flag, 64, timeout)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::Interrupted
            );
        });
        flag.store(false, Ordering::Release);
        commands.write_all(b"c").unwrap();
        assert_eq!(response(), "pending");
        assert_eq!(
            prepare_authorized_input(path, &flag, 64, Duration::from_millis(500))
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        commands.write_all(b"c").unwrap();
        assert_eq!(response(), "fail");
        let failure = prepare_authorized_input(path, &flag, 64, timeout).unwrap_err();
        assert!(failure.raw_os_error().is_some(), "{failure}");
        assert!(SourceSnapshot::capture(path, &flag).is_err());
        assert_eq!(pin_flags(), pins);
        commands.write_all(b"f").unwrap();
        assert_eq!(response(), "retry");
        prepare_authorized_input(path, &flag, 64, timeout).unwrap();
        let snapshot = SourceSnapshot::capture(path, &flag).unwrap();
        snapshot.assert_unchanged(&flag).unwrap();
        assert_eq!(catalog_identity_key(path).unwrap(), key);
        assert_eq!(pin_flags(), pins);
        let expected: Vec<_> = (0..65536).map(|i| (i * 31 + 17) as u8).collect();
        assert_eq!(std::fs::read(path).unwrap(), expected);
        drop(snapshot);
        commands.write_all(b"v").unwrap();
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn cloud_hints_only_affect_waiting_and_wait_is_cancellable() {
        let path = Path::new("unused");
        assert!(!cloud_hint(path, 0));
        for flag in [FILE_ATTRIBUTE_PINNED, FILE_ATTRIBUTE_UNPINNED] {
            assert!(cloud_hint(path, flag));
            assert!(check_tag(flag | FILE_ATTRIBUTE_REPARSE_POINT, 0xa000_0003).is_err());
        }
        assert_eq!(
            wait_for_settle(SETTLE_AGE, &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert!(check_residency(FILE_ATTRIBUTE_OFFLINE).is_err());
    }

    #[test]
    fn accepts_only_cloud_variants_and_rejects_redirectors() {
        for variant in 0..16 {
            assert!(check_tag(FILE_ATTRIBUTE_REPARSE_POINT, 0x9000_001a | (variant << 12)).is_ok());
        }
        for tag in [
            0,
            0xa000_0003,
            0xa000_000c,
            0xb000_001a,
            0x9001_001a,
            0x9000_001b,
        ] {
            assert!(check_tag(FILE_ATTRIBUTE_REPARSE_POINT, tag).is_err());
        }
        assert!(check_tag(0, 0x9000_601a).is_err());
    }

    #[test]
    fn requires_local_file_data_even_under_partially_populated_directories() {
        for flag in [
            FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        ] {
            let flags = FILE_ATTRIBUTE_REPARSE_POINT | flag;
            assert!(check_tag(flags, 0x9000_601a).is_err());
            assert!(check_tag(flags | FILE_ATTRIBUTE_DIRECTORY, 0x9000_601a).is_ok());
        }
    }
}
