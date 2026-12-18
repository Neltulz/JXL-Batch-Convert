//! Persistent dismissals only: checkpoint and archive data are never changed.
use crate::output_commit::journal_io::LockedDirectory;
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    path::Path,
};

pub fn result_key(id: &str, result: &serde_json::Value) -> io::Result<String> {
    let bytes = serde_json::to_vec(&(id, result)).map_err(io::Error::other)?;
    Ok(format!("history-hidden-result-{:x}", Sha256::digest(bytes)))
}
pub fn original_key(record: impl serde::Serialize) -> io::Result<String> {
    let bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
    Ok(format!("history-hidden-original-{:x}", Sha256::digest(bytes)))
}
pub fn archive_key(id: &str) -> String {
    format!("history-hidden-archive-{id}")
}
pub fn is_marker_name(name: &str) -> bool {
    if let Some(hash) = name
        .strip_prefix("history-hidden-result-")
        .or_else(|| name.strip_prefix("history-hidden-original-"))
    {
        return hash.len() == 64
            && hash
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
    }
    name.strip_prefix("history-hidden-archive-")
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id))
}
pub fn hidden(directory: &LockedDirectory, root: &Path, key: &str) -> bool {
    let mut content = Vec::new();
    directory
        .read_locked(&root.join(key))
        .and_then(|f| f.take(16).read_to_end(&mut content))
        .is_ok()
        && content == b"hidden-v1"
}
pub fn hide(root: &Path, keys: &[String]) -> io::Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    let directory = LockedDirectory::open(root)?;
    for key in keys {
        if !is_marker_name(key) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid history marker",
            ));
        }
        if hidden(&directory, root, key) {
            continue;
        }
        let mut file = directory.create_new(&root.join(key))?;
        file.write_all(b"hidden-v1")?;
        file.sync_all()?;
    }
    Ok(())
}
