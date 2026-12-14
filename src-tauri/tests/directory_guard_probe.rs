#![cfg(windows)]
use std::{fs, os::windows::fs::OpenOptionsExt};

#[test]
fn directory_data_access_denies_rename_without_delete_sharing() {
    let root = std::env::temp_dir().join(format!("jxl-dir-probe-{}", std::process::id()));
    let moved = root.with_extension("moved");
    fs::create_dir(&root).unwrap();
    let handle = fs::OpenOptions::new()
        .read(true)
        .access_mode(0x0001 | 0x0080)
        .share_mode(0x0001 | 0x0002)
        .custom_flags(0x02000000 | 0x00200000)
        .open(&root)
        .unwrap();
    let result = fs::rename(&root, &moved);
    drop(handle);
    if result.is_ok() {
        fs::rename(&moved, &root).unwrap();
    }
    fs::remove_dir(&root).unwrap();
    assert!(
        result.is_err(),
        "Directory rename succeeded despite deny-delete sharing"
    );
}
