//! Private, read-only selection of an app-owned checkpoint archive.
//! No IPC, catalog registration, conversion or original action is authorized.
#[cfg(windows)]
use crate::{
    output_commit::journal_io::LockedDirectory,
    source_identity::{ReadPin, SourceIdentity, SourceSnapshot},
};
#[cfg(windows)]
use std::{
    collections::HashMap,
    io::{self, Read},
    path::Path,
    sync::{atomic::AtomicBool, Mutex},
};

/// Session-only grants must be created by trusted inventory after validating
/// the archive. Tokens are consumed before opening; failures require review again.
#[cfg(windows)]
#[derive(Default)]
pub(crate) struct ArchiveGrants(Mutex<HashMap<String, (String, SourceIdentity)>>);

#[cfg(windows)]
impl ArchiveGrants {
    pub(crate) fn revoke(&self, token: &str) {
        if let Ok(mut grants) = self.0.lock() {
            grants.remove(token);
        }
    }
    pub(crate) fn issue(&self, id: &str, identity: SourceIdentity) -> io::Result<String> {
        if !uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
            return Err(io::Error::other("Invalid archive identity"));
        }
        let mut grants = self
            .0
            .lock()
            .map_err(|_| io::Error::other("Archive grants unavailable"))?;
        grants.retain(|_, (existing, _)| existing != id);
        if grants.len() >= 32 {
            return Err(io::Error::other("Archive grant limit reached"));
        }
        let token = uuid::Uuid::new_v4().to_string();
        grants.insert(token.clone(), (id.to_owned(), identity));
        Ok(token)
    }
    pub(crate) fn open(
        &self,
        root: &Path,
        token: &str,
        cancel: &AtomicBool,
    ) -> io::Result<SelectedArchive> {
        let (id, identity) = self
            .0
            .lock()
            .map_err(|_| io::Error::other("Archive grants unavailable"))?
            .remove(token)
            .ok_or_else(|| io::Error::other("Archive review expired"))?;
        SelectedArchive::open(root, &id, Some(&identity), cancel)
    }
}

#[cfg(windows)]
pub(crate) struct SelectedArchive {
    snapshot: SourceSnapshot,
    pin: ReadPin,
    bytes: Vec<u8>,
}

#[cfg(windows)]
impl SelectedArchive {
    /// Resolve a canonical inventory identifier only inside app-owned data.
    pub(crate) fn open(
        root: &Path,
        id: &str,
        expected: Option<&SourceIdentity>,
        cancel: &AtomicBool,
    ) -> io::Result<Self> {
        let root = std::path::absolute(root)?;
        if !uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
            return Err(io::Error::other("Invalid archive identity"));
        }
        let selected = root.join(format!("batch-queue.json.archived-{id}.json"));
        let directory = LockedDirectory::open(&root)?;
        let metadata = std::fs::symlink_metadata(&selected)?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() > 64 * 1024 * 1024
        {
            return Err(io::Error::other("Invalid or oversized archive"));
        }
        let snapshot = SourceSnapshot::capture(&selected, cancel)?;
        if expected.is_some_and(|expected| snapshot.identity != *expected) {
            return Err(io::Error::other("Archive changed since review"));
        }
        let pin = snapshot.pin_read_only(cancel)?;
        let file = directory.read_locked(&selected)?;
        let mut bytes = Vec::new();
        file.take(64 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > 64 * 1024 * 1024 {
            return Err(io::Error::other("Archive exceeds limit"));
        }
        crate::queue_recovery::assess(&bytes, &HashMap::new())?;
        pin.assert_unchanged(cancel)?;
        snapshot.assert_unchanged(cancel)?;
        Ok(Self {
            snapshot,
            pin,
            bytes,
        })
    }

    /// Revalidate before any later handoff; the pin remains held through it.
    pub(crate) fn verified_bytes(&self, cancel: &AtomicBool) -> io::Result<&[u8]> {
        self.pin.assert_unchanged(cancel)?;
        self.snapshot.assert_unchanged(cancel)?;
        Ok(&self.bytes)
    }

    pub(crate) fn path(&self) -> &Path {
        self.snapshot.path()
    }

    pub(crate) fn identity(&self) -> &SourceIdentity {
        &self.snapshot.identity
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_valid_owned_archives_and_retains_contents_on_failure() {
        let root =
            std::env::temp_dir().join(format!("jxl-archive-selection-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let archive = root.join(format!("batch-queue.json.archived-{id}.json"));
        let bytes=serde_json::to_vec(&serde_json::json!({"version":1,"settings":crate::settings::Settings::defaults("",4),"files":[],"states":{},"modified":{}})).unwrap();
        std::fs::write(&archive, &bytes).unwrap();
        let cancel = AtomicBool::new(false);
        let identity = SourceSnapshot::capture(&archive, &cancel).unwrap().identity;
        let selected = SelectedArchive::open(&root, &id, Some(&identity), &cancel).unwrap();
        assert_eq!(selected.verified_bytes(&cancel).unwrap(), bytes);
        assert_eq!(selected.path(), archive);
        let grants = ArchiveGrants::default();
        let token = grants.issue(&id, identity.clone()).unwrap();
        cancel.store(true, std::sync::atomic::Ordering::Release);
        assert!(selected.verified_bytes(&cancel).is_err());
        drop(selected);
        cancel.store(false, std::sync::atomic::Ordering::Release);
        let invalid = root.join("batch-queue.json.archived-invalid.json");
        std::fs::write(&invalid, b"invalid").unwrap();
        assert!(SelectedArchive::open(&root, "../invalid", Some(&identity), &cancel).is_err());
        assert!(
            SelectedArchive::open(root.parent().unwrap(), &id, Some(&identity), &cancel).is_err()
        );
        std::fs::write(&archive, b"corrupt").unwrap();
        assert!(grants.open(&root, &token, &cancel).is_err());
        assert!(grants.open(&root, &token, &cancel).is_err());
        assert!(SelectedArchive::open(&root, &id, Some(&identity), &cancel).is_err());
        assert_eq!(std::fs::read(&archive).unwrap(), b"corrupt");
        std::fs::remove_dir_all(root).unwrap();
    }
}
