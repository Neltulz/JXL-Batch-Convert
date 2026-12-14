//! Windows clipboard write only. No clipboard reads or format enumeration.
use std::io;
pub fn write_with(text: &str, writer: impl FnOnce(&str) -> io::Result<()>) -> io::Result<()> {
    if text.is_empty() || text.contains('\0') || text.len() > 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid diagnostics text",
        ));
    }
    writer(text)
}
#[cfg(windows)]
pub fn write_windows(text: &str, owner: usize) -> io::Result<()> {
    use std::{ffi::c_void, ptr};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(mem: *mut c_void) -> i32;
        fn GlobalFree(mem: *mut c_void) -> *mut c_void;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
        fn CloseClipboard() -> i32;
    }
    if owner == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Clipboard owner unavailable",
        ));
    }
    let data: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let bytes = data
        .len()
        .checked_mul(2)
        .ok_or_else(|| io::Error::other("Clipboard text too large"))?;
    let memory = unsafe { GlobalAlloc(2, bytes) };
    if memory.is_null() {
        return Err(io::Error::last_os_error());
    }
    let locked = unsafe { GlobalLock(memory) };
    if locked.is_null() {
        unsafe { GlobalFree(memory) };
        return Err(io::Error::last_os_error());
    }
    unsafe {
        ptr::copy_nonoverlapping(data.as_ptr(), locked.cast::<u16>(), data.len());
        GlobalUnlock(memory);
    }
    if unsafe { OpenClipboard(owner as *mut c_void) } == 0 {
        unsafe { GlobalFree(memory) };
        return Err(io::Error::last_os_error());
    }
    if unsafe { EmptyClipboard() } == 0 {
        unsafe {
            CloseClipboard();
            GlobalFree(memory)
        };
        return Err(io::Error::last_os_error());
    }
    if unsafe { SetClipboardData(13, memory) }.is_null() {
        unsafe {
            CloseClipboard();
            GlobalFree(memory)
        };
        return Err(io::Error::last_os_error());
    }
    if unsafe { CloseClipboard() } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
#[cfg(not(windows))]
pub fn write_windows(_: &str, _: usize) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Clipboard writing is unavailable on this platform",
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_then_calls_only_writer() {
        let mut seen = String::new();
        write_with("safe", |s| {
            seen = s.into();
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, "safe");
        assert!(write_with("bad\0value", |_| panic!("writer must not run")).is_err());
        assert!(write_with("safe", |_| Err(io::Error::other("failed"))).is_err());
    }
}
