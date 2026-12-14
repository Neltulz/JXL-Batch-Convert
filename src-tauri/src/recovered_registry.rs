//! Private append-only recovery-provenance foundation.
//!
//! Initialization is explicit; a missing marker is never treated as an empty
//! registry. Incomplete records fail closed. This module is not yet connected
//! to recovery or batch IPC: power-loss directory durability and migration of
//! older installations still require resolution.
use crate::{output_commit::journal_io::LockedDirectory, source_identity::SourceIdentity};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

const MARKER: &str = "recovered-provenance-v1";
const DIRECTORY: &str = "recovered-provenance";
const LEGACY: &str = "recovered-provenance-legacy-v1";
const FRESH: &str = "recovered-provenance-fresh-v1";
const MAX_ENTRIES: usize = 10_000;
const MAX_RECORD: u64 = 4096;
const PENDING: &[u8] = b"JXLBC recovered provenance 1 pending\n";

fn ready(count: usize, hash: &Sha256) -> Vec<u8> {
    format!(
        "JXLBC recovered provenance 1 ready {count} {:x}\n",
        hash.clone().finalize()
    )
    .into_bytes()
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn validate(identity: &SourceIdentity) -> io::Result<()> {
    if identity.device.is_empty()
        || identity.inode.is_empty()
        || [
            &identity.device,
            &identity.inode,
            &identity.modified,
            &identity.changed,
        ]
        .iter()
        .any(|s| s.len() > 128 || !s.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
        || identity.sha256.len() != 64
        || !identity.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(invalid("Invalid recovered-source identity"));
    }
    Ok(())
}

/// Call only as an explicit new-install migration, never on missing data at startup.
pub(crate) fn initialize(root: &Path) -> io::Result<()> {
    let parent = LockedDirectory::open(root)?;
    let dir = root.join(DIRECTORY);
    fs::create_dir(&dir)?;
    let _locked = LockedDirectory::open(&dir)?;
    let mut marker = parent.create_new(&root.join(MARKER))?;
    marker.write_all(&ready(0, &Sha256::new()))?;
    marker.sync_all()
}

/// Explicit migration of an existing profile cannot establish its prior
/// recovered identities. The durable legacy marker preserves that limitation.
pub(crate) fn initialize_legacy(root: &Path) -> io::Result<()> {
    let parent = LockedDirectory::open(root)?;
    let mut marker = parent.create_new(&root.join(LEGACY))?;
    marker.write_all(b"JXLBC legacy history unresolved 1\n")?;
    marker.sync_all()?;
    drop(marker);
    initialize(root)
}

/// Establish freshness only when this process creates the absent profile
/// directory itself. Existing directories and interrupted setup remain unknown.
pub(crate) fn prepare_new_profile(root: &Path) -> io::Result<bool> {
    let parent = root
        .parent()
        .ok_or_else(|| invalid("Profile has no parent"))?;
    let _parent = LockedDirectory::open(parent)?;
    match fs::create_dir(root) {
        Ok(()) => (),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(error) => return Err(error),
    }
    let profile = LockedDirectory::open(root)?;
    initialize(root)?;
    let mut marker = profile.create_new(&root.join(FRESH))?;
    let (device, inode) = profile.identity();
    write!(marker, "JXLBC fresh profile 1 {device} {inode}\n")?;
    marker.sync_all()?;
    Ok(true)
}

fn verify_fresh_marker(root: &Path) -> io::Result<()> {
    let profile = LockedDirectory::open(root)?;
    match fs::symlink_metadata(root.join(LEGACY)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        _ => return Err(invalid("Legacy history requires review")),
    }
    let mut marker = profile.read_locked(&root.join(FRESH))?;
    let mut bytes = Vec::new();
    (&mut marker).take(256).read_to_end(&mut bytes)?;
    let (device, inode) = profile.identity();
    if bytes != format!("JXLBC fresh profile 1 {device} {inode}\n").as_bytes() {
        return Err(invalid("Fresh profile marker is invalid"));
    }
    Ok(())
}

fn verified_fresh(root: &Path) -> io::Result<()> {
    verify_fresh_marker(root)?;
    load(root)?;
    Ok(())
}

pub(crate) fn requires_global_safe_policy(root: &Path) -> bool {
    verified_fresh(root).is_err()
}

pub(crate) fn migration_state(root: &Path) -> &'static str {
    if verified_fresh(root).is_ok() {
        return "fresh";
    }
    let marker = root.join(LEGACY);
    let directory = root.join(DIRECTORY);
    let ready = root.join(MARKER);
    let fresh = root.join(FRESH);
    let absent = [&marker, &directory, &ready, &fresh]
        .iter()
        .map(|path| match fs::symlink_metadata(path) {
            Ok(_) => Ok(false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(error) => Err(error),
        })
        .collect::<io::Result<Vec<_>>>();
    match absent {
        Ok(values) if values.iter().all(|v| *v) => return "not-initialized",
        Err(_) => return "needs-review",
        _ => {}
    }
    let verified = || -> io::Result<()> {
        let guard = LockedDirectory::open(root)?;
        let mut file = guard.read_locked(&marker)?;
        let mut bytes = Vec::new();
        (&mut file).take(128).read_to_end(&mut bytes)?;
        if bytes != b"JXLBC legacy history unresolved 1\n" {
            return Err(invalid("Invalid legacy marker"));
        }
        load(root)?;
        Ok(())
    };
    if verified().is_ok() {
        "legacy-history-unresolved"
    } else {
        "needs-review"
    }
}

// A handle opened with no sharing serializes readers and writers across app
// processes and prevents replacing the marker while an operation is in flight.
fn lock_marker(root: &Path) -> io::Result<(LockedDirectory, File)> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    let parent = LockedDirectory::open(root)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root.join(MARKER))?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(invalid("Recovery registry marker is ambiguous"));
    }
    Ok((parent, file))
}

fn set_marker(marker: &mut File, state: &[u8]) -> io::Result<()> {
    marker.seek(SeekFrom::Start(0))?;
    marker.set_len(0)?;
    marker.write_all(state)?;
    marker.sync_all()
}

/// Load every record under locked directory ancestry; any ambiguous or partial
/// record rejects the entire registry.
pub(crate) fn load(root: &Path) -> io::Result<HashMap<(String, String), SourceIdentity>> {
    let (_parent, mut marker) = lock_marker(root)?;
    load_locked(root, &mut marker).map(|(entries, _)| entries)
}

/// Held through batch conversion and its original-action phase. Another process
/// cannot commit recovered identities while this lease remains held.
pub(crate) struct RegistryLease {
    _parent: LockedDirectory,
    _marker: File,
}

pub(crate) fn acquire_batch_lease(
    root: &Path,
) -> io::Result<(
    RegistryLease,
    HashMap<(String, String), SourceIdentity>,
    bool,
)> {
    let (parent, mut marker) = lock_marker(root)?;
    let (entries, _) = load_locked(root, &mut marker)?;
    let fresh = verify_fresh_marker(root).is_ok();
    Ok((
        RegistryLease {
            _parent: parent,
            _marker: marker,
        },
        entries,
        fresh,
    ))
}

fn load_locked(
    root: &Path,
    marker: &mut File,
) -> io::Result<(HashMap<(String, String), SourceIdentity>, Sha256)> {
    marker.seek(SeekFrom::Start(0))?;
    let mut marker_bytes = Vec::new();
    marker.take(128).read_to_end(&mut marker_bytes)?;
    if !marker_bytes.starts_with(b"JXLBC recovered provenance 1 ready ") {
        return Err(invalid(
            "Recovery registry is incomplete or corrupt; review it before continuing",
        ));
    }
    let dir = root.join(DIRECTORY);
    let locked = LockedDirectory::open(&dir)?;
    let mut names = fs::read_dir(&dir)?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    if names.len() > MAX_ENTRIES {
        return Err(invalid("Recovery registry exceeds its limit"));
    }
    names.sort();
    let mut entries = HashMap::new();
    let mut hash = Sha256::new();
    for (index, name) in names.into_iter().enumerate() {
        if name != std::ffi::OsString::from(format!("{index:08}.json")) {
            return Err(invalid("Recovery registry sequence is incomplete"));
        }
        let mut file = locked.read_locked(&dir.join(name))?;
        if file.metadata()?.len() > MAX_RECORD {
            return Err(invalid("Recovery registry record exceeds its limit"));
        }
        let mut bytes = Vec::new();
        (&mut file).take(MAX_RECORD + 1).read_to_end(&mut bytes)?;
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
        let raw: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| invalid("Recovery registry record is corrupt"))?;
        if raw.as_object().is_none_or(|object| object.len() != 6) {
            return Err(invalid("Recovery registry record is invalid"));
        }
        let identity: SourceIdentity = serde_json::from_value(raw)
            .map_err(|_| invalid("Recovery registry identity is invalid"))?;
        validate(&identity)?;
        if entries
            .insert((identity.device.clone(), identity.inode.clone()), identity)
            .is_some()
        {
            return Err(invalid("Duplicate recovery registry identity"));
        }
    }
    if marker_bytes != ready(entries.len(), &hash) {
        return Err(invalid("Recovery registry count or digest does not match"));
    }
    Ok((entries, hash))
}

/// Append with an exclusive cross-process marker. An interrupted process leaves
/// the marker pending, even when the record was only partly written.
pub(crate) fn append(root: &Path, identity: &SourceIdentity) -> io::Result<()> {
    validate(identity)?;
    let (_parent, mut marker) = lock_marker(root)?;
    let (current, mut hash) = load_locked(root, &mut marker)?;
    if let Some(existing) = current.get(&(identity.device.clone(), identity.inode.clone())) {
        return if existing == identity {
            Ok(())
        } else {
            Err(invalid("Recovered file identity changed"))
        };
    }
    if current.len() >= MAX_ENTRIES {
        return Err(invalid("Recovery registry exceeds its limit"));
    }
    let dir = root.join(DIRECTORY);
    let locked = LockedDirectory::open(&dir)?;
    set_marker(&mut marker, PENDING)?;
    let mut file = locked.create_new(&dir.join(format!("{:08}.json", current.len())))?;
    let bytes = serde_json::to_vec(identity).map_err(io::Error::other)?;
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(&bytes);
    file.write_all(&bytes)?;
    file.sync_all()?;
    set_marker(&mut marker, &ready(current.len() + 1, &hash))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    #[test]
    fn restart_and_hardlink_identity_remain_bound_and_corruption_fails_closed() {
        let root =
            std::env::temp_dir().join(format!("jxl-recovered-registry-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        assert!(load(&root).is_err());
        initialize(&root).unwrap();
        let source = root.join("source.png");
        let alias = root.join("alias.png");
        fs::write(&source, b"owned source").unwrap();
        fs::hard_link(&source, &alias).unwrap();
        let identity =
            crate::source_identity::SourceSnapshot::capture(&source, &AtomicBool::new(false))
                .unwrap()
                .identity;
        append(&root, &identity).unwrap();
        let alias_id =
            crate::source_identity::SourceSnapshot::capture(&alias, &AtomicBool::new(false))
                .unwrap()
                .identity;
        assert_eq!(
            load(&root)
                .unwrap()
                .get(&(alias_id.device.clone(), alias_id.inode.clone())),
            Some(&identity)
        );
        let first = root.join(DIRECTORY).join("00000000.json");
        let saved = fs::read(&first).unwrap();
        fs::remove_file(&first).unwrap();
        assert!(load(&root).is_err());
        fs::write(&first, saved).unwrap();
        fs::write(root.join(DIRECTORY).join("00000001.json"), b"{").unwrap();
        assert!(load(&root).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn exclusive_marker_and_interrupted_update_fail_closed() {
        let root =
            std::env::temp_dir().join(format!("jxl-registry-crash-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        initialize(&root).unwrap();
        let (_guard, mut marker) = lock_marker(&root).unwrap();
        assert!(load(&root).is_err());
        set_marker(&mut marker, PENDING).unwrap();
        drop(marker);
        drop(_guard);
        assert!(load(&root).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn legacy_migration_requires_safe_policy_and_preserves_partial_records() {
        let root =
            std::env::temp_dir().join(format!("jxl-registry-migration-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        assert_eq!(migration_state(&root), "not-initialized");
        initialize_legacy(&root).unwrap();
        assert_eq!(migration_state(&root), "legacy-history-unresolved");
        assert!(requires_global_safe_policy(&root));
        assert!(initialize_legacy(&root).is_err());
        fs::write(root.join(MARKER), b"partial").unwrap();
        assert_eq!(migration_state(&root), "needs-review");
        assert!(requires_global_safe_policy(&root));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn fresh_attestation_requires_new_directory_and_is_bound_to_its_identity() {
        let parent =
            std::env::temp_dir().join(format!("jxl-fresh-profile-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&parent).unwrap();
        let fresh = parent.join("fresh");
        assert!(prepare_new_profile(&fresh).unwrap());
        assert_eq!(migration_state(&fresh), "fresh");
        assert!(!requires_global_safe_policy(&fresh));
        assert!(!prepare_new_profile(&fresh).unwrap());
        let old = parent.join("old");
        fs::create_dir(&old).unwrap();
        assert!(!prepare_new_profile(&old).unwrap());
        assert!(requires_global_safe_policy(&old));
        initialize(&old).unwrap();
        fs::copy(fresh.join(FRESH), old.join(FRESH)).unwrap();
        assert!(requires_global_safe_policy(&old));
        assert_eq!(migration_state(&old), "needs-review");
        fs::remove_file(fresh.join(MARKER)).unwrap();
        assert!(requires_global_safe_policy(&fresh));
        assert_eq!(migration_state(&fresh), "needs-review");
        fs::remove_dir_all(parent).unwrap();
    }
    #[test]
    fn batch_lease_excludes_recovery_until_batch_and_actions_finish() {
        let parent =
            std::env::temp_dir().join(format!("jxl-registry-lease-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&parent).unwrap();
        let root = parent.join("profile");
        assert!(prepare_new_profile(&root).unwrap());
        let source = root.join("source.png");
        fs::write(&source, b"owned source").unwrap();
        let identity =
            crate::source_identity::SourceSnapshot::capture(&source, &AtomicBool::new(false))
                .unwrap()
                .identity;
        let (lease, history, fresh) = acquire_batch_lease(&root).unwrap();
        assert!(history.is_empty() && fresh);
        assert!(append(&root, &identity).is_err());
        drop(lease);
        append(&root, &identity).unwrap();
        assert_eq!(load(&root).unwrap().len(), 1);
        fs::remove_dir_all(parent).unwrap();
    }
}
