//! Untrusted, read-only move-journal enumeration for explicit user review.
//! Records never authorize, resume, or execute an original-file action.
use crate::{output_commit::journal_io::LockedDirectory, source_identity::SourceIdentity};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

const MAX_RECORD: u64 = 65536;
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UntrustedRecord {
    pub version: u8,
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub output: PathBuf,
    pub source_identity: SourceIdentity,
    pub output_identity: SourceIdentity,
    pub phase: String,
}
#[derive(Debug)]
pub struct ReviewEntry {
    pub id: String,
    pub intent: Option<UntrustedRecord>,
    pub completion: Option<UntrustedRecord>,
    pub issues: Vec<String>,
}

fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|p| !matches!(p, Component::ParentDir | Component::CurDir))
        && path
            .to_str()
            .is_some_and(|s| s.encode_utf16().count() <= 32767)
}
fn valid_identity(value: &SourceIdentity) -> bool {
    !value.device.is_empty()
        && value.device != "0"
        && !value.inode.is_empty()
        && value.inode != "0"
        && value.sha256.len() == 64
        && value.sha256.bytes().all(|v| v.is_ascii_hexdigit())
}
fn record(
    directory: &LockedDirectory,
    path: &Path,
    id: &str,
    phase: &str,
) -> io::Result<UntrustedRecord> {
    let file = directory.read_locked(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_RECORD + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Record exceeds size limit",
        ));
    }
    let value: UntrustedRecord = serde_json::from_slice(&bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Malformed action record"))?;
    if value.version != 1
        || value.id != id
        || value.phase != phase
        || !valid_path(&value.source)
        || !valid_path(&value.destination)
        || !valid_path(&value.output)
        || value.source == value.destination
        || value.source == value.output
        || value.destination == value.output
        || !valid_identity(&value.source_identity)
        || !valid_identity(&value.output_identity)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid action record fields",
        ));
    }
    Ok(value)
}

/// Enumerates only app-shaped filenames. Invalid filenames bearing the move
/// suffix are returned as issues; no referenced file is opened or modified.
pub fn enumerate(directory: &Path) -> io::Result<Vec<ReviewEntry>> {
    let locked = LockedDirectory::open(directory)?;
    let mut ids = std::collections::BTreeSet::new();
    let mut invalid_names = Vec::new();
    let mut scanned = 0usize;
    for entry in fs::read_dir(directory)? {
        scanned += 1;
        if scanned > 100_000 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Move review inventory exceeds limit",
            ));
        }
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let stem = name
            .strip_suffix(".move-intent.json")
            .or_else(|| name.strip_suffix(".move-complete.json"));
        if let Some(id) = stem {
            if uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
                ids.insert(id.to_owned());
            } else {
                invalid_names.push(name.to_owned());
            }
        }
    }
    let mut result: Vec<_> = invalid_names
        .into_iter()
        .map(|name| ReviewEntry {
            id: name,
            intent: None,
            completion: None,
            issues: vec!["Invalid action record filename".into()],
        })
        .collect();
    for id in ids {
        let mut issues = Vec::new();
        let read = |suffix: &str, phase: &str| {
            record(
                &locked,
                &directory.join(format!("{id}.{suffix}.json")),
                &id,
                phase,
            )
        };
        let intent = match read("move-intent", "intent") {
            Ok(v) => Some(v),
            Err(e) => {
                issues.push(format!("Intent unavailable or invalid: {e}"));
                None
            }
        };
        let completion = match read("move-complete", "complete") {
            Ok(v) => Some(v),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => {
                issues.push(format!("Completion unavailable or invalid: {e}"));
                None
            }
        };
        if let (Some(a), Some(b)) = (&intent, &completion) {
            if a.source != b.source
                || a.destination != b.destination
                || a.output != b.output
                || a.source_identity != b.source_identity
                || a.output_identity != b.output_identity
            {
                issues.push("Intent and completion disagree".into());
            }
        }
        result.push(ReviewEntry {
            id,
            intent,
            completion,
            issues,
        });
    }
    Ok(result)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn lists_invalid_and_unreadable_records_without_touching_sources() {
        let root = std::env::temp_dir().join(format!("jxl-move-review-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"original").unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        fs::write(root.join(format!("{id}.move-intent.json")), b"{}").unwrap();
        fs::write(root.join("bad.move-complete.json"), b"{}").unwrap();
        let entries = enumerate(&root).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| !e.issues.is_empty()));
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn valid_intent_is_reviewable_and_conflicting_completion_is_flagged() {
        use crate::source_identity::SourceSnapshot;
        use std::sync::atomic::AtomicBool;
        let root = std::env::temp_dir().join(format!("jxl-move-review-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let output = root.join("out.jxl");
        let destination = root.join("moved.png");
        fs::write(&source, b"original").unwrap();
        fs::write(&output, b"output").unwrap();
        let cancel = AtomicBool::new(false);
        let s = SourceSnapshot::capture(&source, &cancel)
            .unwrap()
            .identity
            .clone();
        let o = SourceSnapshot::capture(&output, &cancel)
            .unwrap()
            .identity
            .clone();
        let id = uuid::Uuid::new_v4().to_string();
        let mut value = serde_json::json!({"version":1,"id":id,"source":source,"destination":destination,"output":output,"sourceIdentity":s,"outputIdentity":o,"phase":"intent"});
        fs::write(
            root.join(format!("{id}.move-intent.json")),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        let entries = enumerate(&root).unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].intent.is_some());
        assert!(entries[0].completion.is_none());
        assert!(entries[0].issues.is_empty());
        value["phase"] = "complete".into();
        value["destination"] = root.join("other.png").to_str().unwrap().into();
        fs::write(
            root.join(format!("{id}.move-complete.json")),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        let entries = enumerate(&root).unwrap();
        assert_eq!(entries[0].issues, ["Intent and completion disagree"]);
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
}
