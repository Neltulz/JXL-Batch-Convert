//! Private durable collision-attempt evidence. These records authorize no
//! filesystem action and are not connected to the current commit transaction.
//! A missing or invalid outcome always remains uncertain for manual review.
use crate::{output_commit::journal_io::LockedDirectory, source_identity::SourceIdentity};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
const MAX_BYTES: u64 = 64 * 1024;
const MAX_ATTEMPTS: u32 = 10_001;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attempt {
    pub version: u8,
    pub chain_id: String,
    pub sequence: u32,
    pub source: PathBuf,
    pub stage: PathBuf,
    pub destination: PathBuf,
    pub source_identity: SourceIdentity,
    pub stage_identity: SourceIdentity,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Collision {
    version: u8,
    chain_id: String,
    sequence: u32,
    destination: PathBuf,
    stage_identity: SourceIdentity,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Collision,
    Uncertain,
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn path(dir: &Path, id: &str, sequence: u32, suffix: &str) -> PathBuf {
    dir.join(format!("{id}.{sequence}.{suffix}.json"))
}
fn valid(a: &Attempt) -> bool {
    a.version == 1
        && uuid::Uuid::parse_str(&a.chain_id).is_ok()
        && a.sequence < MAX_ATTEMPTS
        && a.source.is_absolute()
        && a.stage.is_absolute()
        && a.destination.is_absolute()
        && crate::output_transaction::valid_stage_location(&a.source, &a.stage, &a.destination)
        && a.stage != a.destination
        && a.source != a.destination
        && [&a.source_identity, &a.stage_identity].iter().all(|i| {
            !i.device.is_empty()
                && !i.inode.is_empty()
                && i.sha256.len() == 64
                && i.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        })
}
fn write_new<T: Serialize>(dir: &LockedDirectory, p: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid("Attempt record too large"));
    }
    let mut file = dir.create_new(p)?;
    file.write_all(&bytes)?;
    file.sync_all()
}
fn read_guarded<T: for<'de> Deserialize<'de>>(
    dir: &LockedDirectory,
    p: &Path,
) -> io::Result<(T, File)> {
    let mut file = dir.read_locked(p)?;
    let mut bytes = Vec::new();
    (&mut file).take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid("Attempt record too large"));
    }
    let value = serde_json::from_slice(&bytes).map_err(|_| invalid("Invalid attempt record"))?;
    Ok((value, file))
}
/// Sync the initial attempt. Later attempts require a valid collision marker.
pub fn begin(directory: &Path, attempt: &Attempt) -> io::Result<PathBuf> {
    if !valid(attempt) || attempt.sequence != 0 {
        return Err(invalid("Invalid initial attempt"));
    }
    let dir = LockedDirectory::open(directory)?;
    let p = path(directory, &attempt.chain_id, 0, "attempt");
    write_new(&dir, &p, attempt)?;
    Ok(p)
}
/// Call only after no-clobber publication has returned a definitive collision;
/// an uncertain or post-publication error must never be marked as collision.
pub fn mark_collision(directory: &Path, attempt: &Attempt) -> io::Result<()> {
    let dir = LockedDirectory::open(directory)?;
    let (stored, _attempt_guard): (Attempt, File) = read_guarded(
        &dir,
        &path(directory, &attempt.chain_id, attempt.sequence, "attempt"),
    )?;
    if !valid(attempt) || stored != *attempt {
        return Err(invalid("Attempt mismatch"));
    }
    let marker = Collision {
        version: 1,
        chain_id: attempt.chain_id.clone(),
        sequence: attempt.sequence,
        destination: attempt.destination.clone(),
        stage_identity: attempt.stage_identity.clone(),
    };
    write_new(
        &dir,
        &path(directory, &attempt.chain_id, attempt.sequence, "collision"),
        &marker,
    )
}
/// Verify the previous collision before appending another destination.
pub fn append(directory: &Path, previous: &Attempt, next: &Attempt) -> io::Result<PathBuf> {
    if !valid(previous)
        || !valid(next)
        || next.sequence != previous.sequence + 1
        || next.chain_id != previous.chain_id
        || next.source != previous.source
        || next.stage != previous.stage
        || next.source_identity != previous.source_identity
        || next.stage_identity != previous.stage_identity
        || next.destination.parent() != previous.destination.parent()
        || next.destination == previous.destination
    {
        return Err(invalid("Invalid attempt chain"));
    }
    let dir = LockedDirectory::open(directory)?;
    let (stored, _attempt_guard): (Attempt, File) = read_guarded(
        &dir,
        &path(directory, &previous.chain_id, previous.sequence, "attempt"),
    )?;
    let (marker, _collision_guard): (Collision, File) = read_guarded(
        &dir,
        &path(
            directory,
            &previous.chain_id,
            previous.sequence,
            "collision",
        ),
    )?;
    if stored != *previous || !marker_matches(&marker, previous) {
        return Err(invalid("Previous attempt is uncertain"));
    }
    let p = path(directory, &next.chain_id, next.sequence, "attempt");
    write_new(&dir, &p, next)?;
    Ok(p)
}
/// Read evidence only. A missing or corrupted marker never implies a collision.
pub fn inspect(directory: &Path, attempt: &Attempt) -> io::Result<Outcome> {
    let dir = LockedDirectory::open(directory)?;
    inspect_locked(&dir, directory, attempt)
}
fn inspect_locked(
    dir: &LockedDirectory,
    directory: &Path,
    attempt: &Attempt,
) -> io::Result<Outcome> {
    let (stored, _attempt_guard): (Attempt, File) = read_guarded(
        dir,
        &path(directory, &attempt.chain_id, attempt.sequence, "attempt"),
    )?;
    if !valid(attempt) || stored != *attempt {
        return Err(invalid("Attempt mismatch"));
    }
    let (marker, _collision_guard): (Collision, File) = match read_guarded(
        dir,
        &path(directory, &attempt.chain_id, attempt.sequence, "collision"),
    ) {
        Ok(v) => v,
        Err(_) => return Ok(Outcome::Uncertain),
    };
    Ok(if marker_matches(&marker, attempt) {
        Outcome::Collision
    } else {
        Outcome::Uncertain
    })
}
fn marker_matches(marker: &Collision, attempt: &Attempt) -> bool {
    marker.version == 1
        && marker.chain_id == attempt.chain_id
        && marker.sequence == attempt.sequence
        && marker.destination == attempt.destination
        && marker.stage_identity == attempt.stage_identity
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    fn identity() -> SourceIdentity {
        SourceIdentity {
            device: "1".into(),
            inode: "2".into(),
            size: 5,
            modified: "3".into(),
            changed: "4".into(),
            sha256: "a".repeat(64),
        }
    }
    #[test]
    fn interrupted_collision_chain_is_conservative_and_append_only() {
        let root = std::env::temp_dir().join(format!("jxl-attempt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let first = Attempt {
            version: 1,
            chain_id: uuid::Uuid::new_v4().to_string(),
            sequence: 0,
            source: root.join("source.png"),
            stage: root.join("stage.jxl"),
            destination: root.join("out.jxl"),
            source_identity: identity(),
            stage_identity: identity(),
        };
        let mut second = first.clone();
        second.sequence = 1;
        second.destination = root.join("out (1).jxl");
        begin(&root, &first).unwrap();
        assert_eq!(inspect(&root, &first).unwrap(), Outcome::Uncertain);
        assert!(append(&root, &first, &second).is_err());
        mark_collision(&root, &first).unwrap();
        assert_eq!(inspect(&root, &first).unwrap(), Outcome::Collision);
        let mut altered = second.clone();
        altered.stage_identity.sha256 = "b".repeat(64);
        assert!(append(&root, &first, &altered).is_err());
        append(&root, &first, &second).unwrap();
        assert!(append(&root, &first, &second).is_err());
        assert_eq!(inspect(&root, &second).unwrap(), Outcome::Uncertain);
        let marker = path(&root, &first.chain_id, 0, "collision");
        std::fs::write(&marker, b"{} ").unwrap();
        assert_eq!(inspect(&root, &first).unwrap(), Outcome::Uncertain);
        let mut third = second.clone();
        third.sequence = 2;
        third.destination = root.join("out (2).jxl");
        assert!(append(&root, &second, &third).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
