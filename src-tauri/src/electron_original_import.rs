//! Bounded, read-only inventory of an explicitly selected Electron
//! `original-actions` directory. Records and identities are untrusted;
//! this code does not open image files, copy data, dismiss reviews, recover
//! staging permissions, resume actions, or authorize any filesystem action.
//!
//! Callers must arrange that Electron is not concurrently writing this journal.
//! The before/after inventory detects many races, but is not an interprocess
//! lock and cannot prove that no writer starts after assessment.
use crate::{
    output_commit::journal_io::LockedDirectory, settings_migration::migrate_electron_settings,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

const MAX_ENTRIES: usize = 4096;
const MAX_RECORD_BYTES: u64 = 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElectronOriginalReview {
    pub id: String,
    pub file_id: String,
    pub source_path: String,
    pub output_path: String,
    pub destination_path: Option<String>,
    pub staging_path: Option<String>,
    pub conversion: String,
    pub action: String,
    pub phase: String,
    pub recorded_status: String,
    pub message: String,
    pub reasons: Vec<String>,
    pub dismissed: bool,
    pub identity_unverified: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalIssue {
    pub name: String,
    pub message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElectronJournalAssessment {
    pub source_directory: PathBuf,
    pub reviews: Vec<ElectronOriginalReview>,
    pub issues: Vec<JournalIssue>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn canonical_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string().eq_ignore_ascii_case(value))
}
fn valid_path(value: &str) -> bool {
    let path = Path::new(value);
    path.is_absolute()
        && value.encode_utf16().count() <= 32767
        && !path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
}
fn text<'a>(record: &'a Value, key: &str, max: usize) -> io::Result<&'a str> {
    record
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= max)
        .ok_or_else(|| invalid("Invalid journal field"))
}
fn identity(value: &Value) -> bool {
    let Some(value) = value.as_object() else {
        return false;
    };
    let numeric = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|v| v.parse::<u64>().is_ok())
    };
    value.len() == 6
        && numeric("device")
        && numeric("inode")
        && value.get("size").and_then(Value::as_u64).is_some()
        && ["modified", "changed"].iter().all(|key| {
            value
                .get(*key)
                .and_then(Value::as_str)
                .is_some_and(|v| v.parse::<i128>().is_ok())
        })
        && value
            .get("sha256")
            .and_then(Value::as_str)
            .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()))
}
fn parse_record(id: &str, bytes: &[u8]) -> io::Result<ElectronOriginalReview> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|_| invalid("Malformed journal JSON"))?;
    if value.get("version").and_then(Value::as_u64) != Some(1) || text(&value, "id", 36)? != id {
        return Err(invalid("Journal identifier mismatch"));
    }
    let file_id = text(&value, "fileId", 36)?;
    if !canonical_uuid(file_id) {
        return Err(invalid("Invalid file identifier"));
    }
    let source_path = text(&value, "sourcePath", 32767)?;
    let output_path = text(&value, "outputPath", 32767)?;
    if !valid_path(source_path) || !valid_path(output_path) {
        return Err(invalid("Invalid journal path"));
    }
    let destination_path = match value.get("destinationPath") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|s| valid_path(s))
                .ok_or_else(|| invalid("Invalid destination path"))?
                .to_owned(),
        ),
    };
    let staging_path = match value.get("stagingPath") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|s| valid_path(s))
                .ok_or_else(|| invalid("Invalid staging path"))?
                .to_owned(),
        ),
    };
    let conversion = text(&value, "conversion", 32)?;
    let action = text(&value, "action", 32)?;
    let phase = text(&value, "phase", 32)?;
    let status = text(&value, "status", 32)?;
    if !["encoding", "committed", "failed", "cancelled"].contains(&conversion)
        || !["keep", "move", "archive", "recycle", "delete"].contains(&action)
        || ![
            "planned",
            "verified",
            "action-intent",
            "destination-written",
            "complete",
        ]
        .contains(&phase)
        || ![
            "pending", "kept", "moved", "archived", "recycled", "deleted", "blocked", "failed",
        ]
        .contains(&status)
    {
        return Err(invalid("Unknown journal state"));
    }
    for key in [
        "sourceIdentity",
        "outputIdentity",
        "stagedIdentity",
        "archiveIdentity",
    ] {
        if value.get(key).is_some_and(|item| !identity(item)) {
            return Err(invalid("Malformed recorded identity"));
        }
    }
    let _updated_at = text(&value, "updatedAt", 128)?;
    if let Some(original_action) = value.get("archiveOriginalAction") {
        if !original_action
            .as_str()
            .is_some_and(|v| ["keep", "move", "recycle", "delete"].contains(&v))
        {
            return Err(invalid("Invalid archived action"));
        }
    }
    if let Some(times) = value.get("sourceTimes") {
        let times = times
            .as_object()
            .ok_or_else(|| invalid("Invalid source times"))?;
        if times.len() != 2
            || ["accessNs", "modifiedNs"].iter().any(|key| {
                !times
                    .get(*key)
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.parse::<i128>().is_ok())
            })
        {
            return Err(invalid("Invalid source times"));
        }
    }
    migrate_electron_settings(
        value
            .get("settings")
            .cloned()
            .ok_or_else(|| invalid("Missing recorded settings"))?,
    )
    .map_err(|_| invalid("Invalid recorded settings"))?;
    let reasons = value
        .get("reasons")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("Missing journal reasons"))?;
    if reasons.len() > 128
        || reasons
            .iter()
            .any(|r| !r.as_str().is_some_and(|s| s.len() <= 4096))
    {
        return Err(invalid("Invalid journal reasons"));
    }
    Ok(ElectronOriginalReview {
        id: id.into(),
        file_id: file_id.into(),
        source_path: source_path.into(),
        output_path: output_path.into(),
        destination_path,
        staging_path,
        conversion: conversion.into(),
        action: action.into(),
        phase: phase.into(),
        recorded_status: status.into(),
        message: text(&value, "message", 32767)?.into(),
        reasons: reasons
            .iter()
            .map(|r| r.as_str().unwrap().to_owned())
            .collect(),
        dismissed: false,
        identity_unverified: true,
    })
}
fn names(directory: &Path) -> io::Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for item in std::fs::read_dir(directory)? {
        let name = item?
            .file_name()
            .into_string()
            .map_err(|_| invalid("Non-Unicode journal filename"))?;
        if names.len() >= MAX_ENTRIES {
            return Err(invalid("Too many journal entries"));
        }
        names.insert(name);
    }
    Ok(names)
}
fn read_bounded(
    locked: &LockedDirectory,
    path: &Path,
    total: &mut u64,
    guards: &mut Vec<std::fs::File>,
) -> io::Result<Vec<u8>> {
    let mut file = locked.read_locked(path)?;
    let size = file.metadata()?.len();
    if size > MAX_RECORD_BYTES || total.checked_add(size).is_none_or(|n| n > MAX_TOTAL_BYTES) {
        return Err(invalid("Journal read limit exceeded"));
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(invalid("Journal record too large"));
    }
    *total += bytes.len() as u64;
    guards.push(file);
    Ok(bytes)
}

pub fn assess_electron_originals(directory: &Path) -> io::Result<ElectronJournalAssessment> {
    if !directory.is_absolute()
        || directory.file_name().and_then(|v| v.to_str()) != Some("original-actions")
        || directory
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(invalid("Invalid Electron original-actions directory"));
    }
    let locked = LockedDirectory::open(directory)?;
    let before = names(directory)?;
    let mut records = BTreeMap::new();
    let mut dismissed = BTreeSet::new();
    let mut issues = Vec::new();
    let mut total = 0;
    let mut guards = Vec::new();
    for name in &before {
        let id_json = name.strip_suffix(".json").filter(|id| canonical_uuid(id));
        let id_marker = name
            .strip_suffix(".dismissed")
            .filter(|id| canonical_uuid(id));
        if let Some(id) = id_json {
            match read_bounded(&locked, &directory.join(name), &mut total, &mut guards)
                .and_then(|bytes| parse_record(id, &bytes))
            {
                Ok(review) => {
                    if records.insert(id.to_ascii_lowercase(), review).is_some() {
                        return Err(invalid("Duplicate journal identifiers"));
                    }
                }
                Err(_) => issues.push(JournalIssue {
                    name: name.clone(),
                    message: "Record is unreadable or invalid; retained for review.".into(),
                }),
            }
        } else if let Some(id) = id_marker {
            match read_bounded(&locked, &directory.join(name), &mut total, &mut guards) {
                Ok(bytes) if bytes == b"dismissed" => {
                    if !dismissed.insert(id.to_ascii_lowercase()) {
                        return Err(invalid("Duplicate dismissal identifiers"));
                    }
                }
                _ => issues.push(JournalIssue {
                    name: name.clone(),
                    message: "Dismissal marker is unreadable or invalid; retained for review."
                        .into(),
                }),
            }
        } else {
            issues.push(JournalIssue {
                name: name.clone(),
                message: "Unrecognized or unfinished journal entry; retained for review.".into(),
            });
        }
    }
    if before != names(directory)? {
        return Err(invalid("Journal changed during assessment"));
    }
    for id in &dismissed {
        if let Some(record) = records.get_mut(id) {
            record.dismissed = true;
        } else {
            issues.push(JournalIssue {
                name: format!("{id}.dismissed"),
                message: "Dismissal marker has no valid record; retained for review.".into(),
            });
        }
    }
    Ok(ElectronJournalAssessment {
        source_directory: directory.to_path_buf(),
        reviews: records.into_values().collect(),
        issues,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use serde_json::json;
    use std::{fs, os::windows::fs::OpenOptionsExt};

    fn fixture() -> (PathBuf, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("jxl-electron-originals-{}", uuid::Uuid::new_v4()));
        let journal = root.join("original-actions");
        fs::create_dir_all(&journal).unwrap();
        (root, journal)
    }
    fn record(root: &Path, id: &str) -> Value {
        let identity = json!({"device":"1","inode":"2","size":12,"modified":"3","changed":"4","sha256":"a".repeat(64)});
        json!({"version":1,"id":id,"fileId":uuid::Uuid::new_v4().to_string(),"sourcePath":root.join("source.png"),"outputPath":root.join("output.jxl"),"destinationPath":root.join("preserved.png"),"conversion":"committed","action":"move","phase":"action-intent","status":"pending","message":"Interrupted move","reasons":["layers"],"settings":serde_json::to_value(Settings::defaults("",4)).unwrap(),"sourceIdentity":identity,"outputIdentity":identity,"updatedAt":"2026-01-01T00:00:00.000Z"})
    }
    #[test]
    fn preserves_all_originals_and_lists_dismissed_and_unresolved_records() {
        let (root, journal) = fixture();
        let source = root.join("source.png");
        fs::write(&source, b"do not change").unwrap();
        let active = uuid::Uuid::new_v4().to_string();
        let dismissed = uuid::Uuid::new_v4().to_string();
        for id in [&active, &dismissed] {
            fs::write(
                journal.join(format!("{id}.json")),
                serde_json::to_vec(&record(&root, id)).unwrap(),
            )
            .unwrap();
        }
        fs::write(journal.join(format!("{dismissed}.dismissed")), b"dismissed").unwrap();
        let assessed = assess_electron_originals(&journal).unwrap();
        assert_eq!(assessed.reviews.len(), 2);
        assert!(assessed.issues.is_empty());
        assert!(assessed.reviews.iter().all(|item| item.identity_unverified));
        assert!(
            assessed
                .reviews
                .iter()
                .find(|item| item.id == dismissed)
                .unwrap()
                .dismissed
        );
        assert!(
            !assessed
                .reviews
                .iter()
                .find(|item| item.id == active)
                .unwrap()
                .dismissed
        );
        assert_eq!(fs::read(source).unwrap(), b"do not change");
        assert!(!root.join("preserved.png").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_records_orphan_markers_and_fragments_are_explicit() {
        let (root, journal) = fixture();
        let id = uuid::Uuid::new_v4().to_string();
        let malformed = format!("{id}.json");
        fs::write(journal.join(&malformed), b"broken").unwrap();
        let orphan = format!("{}.dismissed", uuid::Uuid::new_v4());
        fs::write(journal.join(&orphan), b"dismissed").unwrap();
        let fragment = format!("{}.{}.tmp", uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        fs::write(journal.join(&fragment), b"retain").unwrap();
        let assessed = assess_electron_originals(&journal).unwrap();
        assert!(assessed.reviews.is_empty());
        assert_eq!(assessed.issues.len(), 3);
        for name in [&malformed, &orphan, &fragment] {
            assert!(assessed.issues.iter().any(|issue| &issue.name == name));
            assert!(journal.join(name).is_file());
        }
        assert_eq!(fs::read(journal.join(&fragment)).unwrap(), b"retain");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unreadable_or_oversized_records_are_reported_without_mutation() {
        let (root, journal) = fixture();
        let id = uuid::Uuid::new_v4().to_string();
        let path = journal.join(format!("{id}.json"));
        let bytes = serde_json::to_vec(&record(&root, &id)).unwrap();
        fs::write(&path, &bytes).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let assessment = assess_electron_originals(&journal).unwrap();
        assert!(assessment.reviews.is_empty());
        assert_eq!(assessment.issues.len(), 1);
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        let file = fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        file.set_len(MAX_RECORD_BYTES + 1).unwrap();
        drop(file);
        assert_eq!(assess_electron_originals(&journal).unwrap().issues.len(), 1);
        assert_eq!(fs::metadata(path).unwrap().len(), MAX_RECORD_BYTES + 1);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_identity_and_unrecognized_paths_fail_closed() {
        let (root, journal) = fixture();
        let id = uuid::Uuid::new_v4().to_string();
        let mut value = record(&root, &id);
        value["sourceIdentity"]["sha256"] = "bad".into();
        fs::write(
            journal.join(format!("{id}.json")),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        assert_eq!(assess_electron_originals(&journal).unwrap().issues.len(), 1);
        assert!(assess_electron_originals(Path::new("original-actions")).is_err());
        assert!(assess_electron_originals(&root).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
