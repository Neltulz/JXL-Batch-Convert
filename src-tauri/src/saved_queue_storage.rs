//! Private, selected-path queue storage. This module does not open dialogs,
//! authorize source paths, restore a queue, or start conversions.
use crate::{output_commit::journal_io::LockedDirectory, saved_queue_schema};
use std::{
    io::{self, Read, Write},
    path::Path,
};

const MAX_BYTES: u64 = 16 * 1024 * 1024;

fn parent(path: &Path) -> io::Result<&Path> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Queue path must name an absolute local file",
        ));
    }
    path.parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Queue parent unavailable"))
}

/// Only a path returned by an explicit native picker may be passed here.
/// This routine never replaces an existing file, even if the picker selected it.
pub fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    saved_queue_schema::parse(bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid saved queue"))?;
    let dir = LockedDirectory::open(parent(path)?)?;
    let mut file = dir.create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Read a bounded selected manifest under a locked parent. Its source entries
/// remain unverified until separately inspected and matched to their identities.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let dir = LockedDirectory::open(parent(path)?)?;
    let file = dir.read_locked(path)?;
    if file.metadata()?.len() > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Queue exceeds size limit",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Queue exceeds size limit",
        ));
    }
    saved_queue_schema::parse(&bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid saved queue"))?;
    Ok(bytes)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn selected_queue_is_validated_and_never_overwrites() {
        let root = std::env::temp_dir().join(format!("jxl-queue-storage-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("queue.json");
        let bytes = serde_json::to_vec(&serde_json::json!({"version":3,"files":[],"settings":crate::settings::Settings::defaults("encoder", 4)})).unwrap();
        write_new(&path, &bytes).unwrap();
        assert_eq!(read(&path).unwrap(), bytes);
        assert!(write_new(&path, &bytes).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let invalid = root.join("invalid.json");
        assert!(write_new(&invalid, b"{}").is_err());
        assert!(!invalid.exists());
        std::fs::write(&invalid, b"{}").unwrap();
        assert!(read(&invalid).is_err());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(invalid).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
