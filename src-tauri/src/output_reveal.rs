//! Session-only output reveal. Durable recovery records do not confer trust.
use crate::{
    original_review_receipts::ReceiptRegistry,
    source_identity::{same_verified_output, SourceSnapshot},
};
use std::{io, path::Path, sync::atomic::AtomicBool};

/// Pins the verified output through the synchronous shell handoff. A later
/// replacement after Explorer takes over cannot be ruled out by this API.
pub fn reveal_with(
    registry: &ReceiptRegistry,
    id: &str,
    show: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    if uuid::Uuid::parse_str(id).is_err() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid file ID",
        ));
    }
    let receipt = registry.get(id)?;
    let output = &receipt.receipt.destination;
    let cancel = AtomicBool::new(false);
    let snapshot = SourceSnapshot::capture(output, &cancel)?;
    if !same_verified_output(&snapshot.identity, receipt.receipt.output_identity()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Output changed since conversion",
        ));
    }
    let pin = snapshot.pin_read_only(&cancel)?;
    show(output)?;
    pin.assert_unchanged(&cancel)
}

#[cfg(windows)]
pub fn show_in_explorer(path: &Path) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr};
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut core::ffi::c_void, flags: u32) -> i32;
        fn CoUninitialize();
        fn CoTaskMemFree(ptr: *mut core::ffi::c_void);
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHParseDisplayName(
            name: *const u16,
            bind: *mut core::ffi::c_void,
            pidl: *mut *mut core::ffi::c_void,
            attributes: u32,
            result: *mut u32,
        ) -> i32;
        fn SHOpenFolderAndSelectItems(
            folder: *const core::ffi::c_void,
            count: u32,
            items: *const *const core::ffi::c_void,
            flags: u32,
        ) -> i32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    if wide[..wide.len() - 1].contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid output path",
        ));
    }
    let hr = unsafe { CoInitializeEx(ptr::null_mut(), 2) };
    if hr < 0 {
        return Err(io::Error::other("Could not initialize Explorer request"));
    }
    let mut item = ptr::null_mut();
    let parsed = unsafe {
        SHParseDisplayName(
            wide.as_ptr(),
            ptr::null_mut(),
            &mut item,
            0,
            ptr::null_mut(),
        )
    };
    let opened = if parsed >= 0 && !item.is_null() {
        unsafe { SHOpenFolderAndSelectItems(item, 0, ptr::null(), 0) }
    } else {
        -1
    };
    if !item.is_null() {
        unsafe { CoTaskMemFree(item) }
    }
    unsafe { CoUninitialize() };
    if opened < 0 {
        Err(io::Error::other("Could not reveal output in Explorer"))
    } else {
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn only_verified_unchanged_session_output_reaches_shell_handoff() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("jxl-reveal-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let output = root.join("out.jxl");
        fs::write(&source, b"source").unwrap();
        let cancel = AtomicBool::new(false);
        let stage =
            crate::output_transaction::StagedOutput::create(&root, &root.join("journal")).unwrap();
        stage.write_bounded(b"verified", 1024, &cancel).unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = crate::output_commit::commit_png(
            crate::pixel_conversion::ConvertedStage::fixture(
                stage,
                verified,
                source.clone(),
                snapshot,
            ),
            &source,
            &output,
            &cancel,
        )
        .unwrap();
        let registry = ReceiptRegistry::default();
        let id = uuid::Uuid::new_v4().to_string();
        registry.insert(id.clone(), receipt, true).unwrap();
        let mut called = false;
        reveal_with(&registry, &id, |path| {
            called = true;
            assert_eq!(path, &output);
            Ok(())
        })
        .unwrap();
        assert!(called);
        fs::write(&output, b"modified").unwrap();
        called = false;
        assert!(reveal_with(&registry, &id, |_| {
            called = true;
            Ok(())
        })
        .is_err());
        assert!(!called);
        assert!(
            reveal_with(&registry, &uuid::Uuid::new_v4().to_string(), |_| panic!(
                "unexpected handoff"
            ))
            .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }
}
