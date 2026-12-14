//! Bounded, read-only inventory of untrusted recycle staging records. These
//! records do not prove a physical file state or authorize/resume an action.
use crate::{
    output_commit::journal_io::LockedDirectory,
    source_identity::{same_verified_output, SourceIdentity},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

const MAX_RECORD: u64 = 128 * 1024;
const MAX_TOTAL: usize = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Intent {
    version: u8,
    id: String,
    phase: String,
    source: PathBuf,
    output: PathBuf,
    staging: PathBuf,
    source_identity: SourceIdentity,
    output_identity: SourceIdentity,
    restore_location: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Marker {
    version: u8,
    phase: String,
    intent: PathBuf,
    staging: PathBuf,
    source_identity: SourceIdentity,
    restore_location: String,
}
#[derive(Default)]
struct Pending {
    intent: Option<Intent>,
    staged: Option<Marker>,
    attempted: Option<Marker>,
    returned: Option<Marker>,
    issues: Vec<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleReview {
    pub id: String,
    pub disposition: &'static str,
    pub source_path: Option<PathBuf>,
    pub output_path: Option<PathBuf>,
    pub staging_path: Option<PathBuf>,
    pub issues: Vec<String>,
}

fn uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|v| v.to_string() == value)
}
fn path(value: &Path) -> bool {
    value.is_absolute()
        && value
            .to_str()
            .is_some_and(|s| s.encode_utf16().count() <= 32767)
        && value
            .components()
            .all(|c| !matches!(c, Component::ParentDir | Component::CurDir))
}
fn identity(value: &SourceIdentity) -> bool {
    [&value.device, &value.inode, &value.modified, &value.changed]
        .iter()
        .all(|s| !s.is_empty() && s.len() <= 128)
        && value.device != "0"
        && value.inode != "0"
        && value.sha256.len() == 64
        && value.sha256.bytes().all(|b| b.is_ascii_hexdigit())
}
fn read(dir: &LockedDirectory, path: &Path, total: &mut usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    dir.read_locked(path)?
        .take(MAX_RECORD + 1)
        .read_to_end(&mut bytes)?;
    *total = total
        .checked_add(bytes.len())
        .ok_or_else(|| io::Error::other("Inventory size overflow"))?;
    if *total > MAX_TOTAL {
        return Err(io::Error::other("Recycle inventory exceeds size limit"));
    }
    if bytes.len() as u64 > MAX_RECORD {
        return Err(io::Error::other("Record exceeds size limit"));
    }
    Ok(bytes)
}
fn invalid(id: String, message: &str) -> RecycleReview {
    RecycleReview {
        id,
        disposition: "invalid-needs-review",
        source_path: None,
        output_path: None,
        staging_path: None,
        issues: vec![message.into()],
    }
}

/// `directory` is the trusted app-owned journal root. Foreign/malformed records
/// are displayed as invalid, and referenced source paths are never opened.
pub fn enumerate(directory: &Path) -> io::Result<Vec<RecycleReview>> {
    let guard = LockedDirectory::open(directory)?;
    let mut groups = BTreeMap::<String, Pending>::new();
    let mut bad = Vec::new();
    let mut total = 0usize;
    for (count, entry) in fs::read_dir(directory)?.enumerate() {
        if count >= MAX_ENTRIES {
            return Err(io::Error::other("Recycle inventory entry limit exceeded"));
        }
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("recycle-") {
            bad.push(invalid(name, "Unrecognized recycle journal entry"));
            continue;
        }
        let Some(stem) = name
            .strip_prefix("recycle-")
            .and_then(|v| v.strip_suffix(".json"))
        else {
            bad.push(invalid(name, "Unrecognized recycle record filename"));
            continue;
        };
        let marker = [
            ("handoff-attempt-", "handoff-attempted-unknown"),
            ("handoff-return-", "handoff-returned-unverified"),
            ("staged-", "staged-needs-review"),
        ]
        .into_iter()
        .find_map(|(prefix, phase)| stem.strip_prefix(prefix).map(|id| (id, phase)));
        let (id, phase) = marker.unwrap_or((stem, "pending-review"));
        if !uuid(id) {
            bad.push(invalid(name, "Invalid recycle record identifier"));
            continue;
        }
        let bytes = match read(&guard, &entry.path(), &mut total) {
            Ok(v) => v,
            Err(error) => {
                if total > MAX_TOTAL {
                    return Err(error);
                }
                bad.push(invalid(name, &format!("Record unavailable: {error}")));
                continue;
            }
        };
        if phase == "pending-review" {
            let intent: Intent = match serde_json::from_slice(&bytes) {
                Ok(v) => v,
                Err(_) => {
                    bad.push(invalid(name, "Malformed recycle intent"));
                    continue;
                }
            };
            if intent.version != 1
                || intent.id != id
                || intent.phase != phase
                || intent.restore_location != "staging"
                || !path(&intent.source)
                || !path(&intent.output)
                || !path(&intent.staging)
                || intent.source == intent.output
                || intent.source == intent.staging
                || intent.output == intent.staging
                || !identity(&intent.source_identity)
                || !identity(&intent.output_identity)
                || intent.staging.file_name().and_then(|n| n.to_str())
                    != Some(format!("{id}.original").as_str())
            {
                bad.push(invalid(name, "Invalid recycle intent"));
                continue;
            }
            groups.entry(id.to_owned()).or_default().intent = Some(intent);
        } else {
            let marker: Marker = match serde_json::from_slice(&bytes) {
                Ok(v) => v,
                Err(_) => {
                    bad.push(invalid(name, "Malformed recycle marker"));
                    continue;
                }
            };
            let target = marker
                .intent
                .file_name()
                .and_then(|v| v.to_str())
                .and_then(|s| s.strip_prefix("recycle-"))
                .and_then(|s| s.strip_suffix(".json"));
            let Some(target) = target.filter(|v| uuid(v)) else {
                bad.push(invalid(name, "Invalid recycle marker intent"));
                continue;
            };
            if marker.version != 1
                || marker.phase != phase
                || marker.restore_location != "staging"
                || marker.intent.parent() != Some(directory)
                || !path(&marker.intent)
                || !path(&marker.staging)
                || !identity(&marker.source_identity)
            {
                bad.push(invalid(name, "Invalid recycle marker"));
                continue;
            }
            let group = groups.entry(target.to_owned()).or_default();
            let slot = match phase {
                "staged-needs-review" => &mut group.staged,
                "handoff-attempted-unknown" => &mut group.attempted,
                _ => &mut group.returned,
            };
            if slot.replace(marker).is_some() {
                group.issues.push(format!("Duplicate {phase} record"));
            }
        }
    }
    for (id, mut group) in groups {
        if let Some(intent) = &group.intent {
            for marker in [&group.staged, &group.attempted, &group.returned]
                .into_iter()
                .flatten()
            {
                if marker.staging != intent.staging
                    || !same_verified_output(&marker.source_identity, &intent.source_identity)
                {
                    group.issues.push("Recycle records disagree".into());
                }
            }
        } else {
            group
                .issues
                .push("Recycle intent missing or invalid".into());
        }
        if group.attempted.is_some() && group.staged.is_none() {
            group
                .issues
                .push("Handoff record lacks staging record".into());
        }
        if group.returned.is_some() && group.attempted.is_none() {
            group
                .issues
                .push("Returned handoff lacks attempt record".into());
        }
        let disposition = if !group.issues.is_empty() {
            "invalid-needs-review"
        } else if group.returned.is_some() {
            "handoff-returned-unverified"
        } else if group.attempted.is_some() {
            "handoff-attempted-unknown"
        } else if group.staged.is_some() {
            "staged-needs-review"
        } else {
            "intent-outcome-unknown"
        };
        let (source_path, output_path, staging_path) = group
            .intent
            .map(|v| (Some(v.source), Some(v.output), Some(v.staging)))
            .unwrap_or((None, None, None));
        bad.push(RecycleReview {
            id,
            disposition,
            source_path,
            output_path,
            staging_path,
            issues: group.issues,
        });
    }
    bad.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn identity_value() -> serde_json::Value {
        json!({"device":"1","inode":"2","size":42,"modified":"3","changed":"4","sha256":"a".repeat(64)})
    }
    fn fixture() -> (PathBuf, String, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("jxl-recycle-review-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let stage = root.join(format!("{id}.original"));
        let value = json!({"version":1,"id":id,"phase":"pending-review","source":root.join("source.png"),"output":root.join("output.jxl"),"staging":stage,"sourceIdentity":identity_value(),"outputIdentity":identity_value(),"restoreLocation":"staging"});
        fs::write(
            root.join(format!("recycle-{id}.json")),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        (root, id, stage)
    }
    fn marker(root: &Path, id: &str, stage: &Path, prefix: &str, phase: &str) {
        let value = json!({"version":1,"phase":phase,"intent":root.join(format!("recycle-{id}.json")),"staging":stage,"sourceIdentity":identity_value(),"restoreLocation":"staging"});
        fs::write(
            root.join(format!("recycle-{prefix}-{}.json", uuid::Uuid::new_v4())),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
    }
    #[test]
    fn reports_recorded_phases_without_touching_referenced_paths() {
        let (root, id, stage) = fixture();
        assert_eq!(
            enumerate(&root).unwrap()[0].disposition,
            "intent-outcome-unknown"
        );
        marker(&root, &id, &stage, "staged", "staged-needs-review");
        assert_eq!(
            enumerate(&root).unwrap()[0].disposition,
            "staged-needs-review"
        );
        marker(
            &root,
            &id,
            &stage,
            "handoff-attempt",
            "handoff-attempted-unknown",
        );
        assert_eq!(
            enumerate(&root).unwrap()[0].disposition,
            "handoff-attempted-unknown"
        );
        marker(
            &root,
            &id,
            &stage,
            "handoff-return",
            "handoff-returned-unverified",
        );
        assert_eq!(
            enumerate(&root).unwrap()[0].disposition,
            "handoff-returned-unverified"
        );
        assert!(!stage.exists());
        assert!(!root.join("source.png").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_or_orphaned_records_remain_visible() {
        let (root, id, stage) = fixture();
        marker(
            &root,
            &id,
            &stage,
            "handoff-return",
            "handoff-returned-unverified",
        );
        fs::write(root.join("recycle-not-a-uuid.json"), b"bad").unwrap();
        let entries = enumerate(&root).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries
            .iter()
            .all(|e| e.disposition == "invalid-needs-review"));
        assert!(entries
            .iter()
            .any(|e| e.issues.iter().any(|s| s.contains("lacks attempt"))));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn oversized_record_remains_visible_and_unchanged() {
        let (root, id, _) = fixture();
        let record = root.join(format!("recycle-{id}.json"));
        let bytes = vec![b'x'; MAX_RECORD as usize + 1];
        fs::write(&record, &bytes).unwrap();
        let entries = enumerate(&root).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].disposition, "invalid-needs-review");
        assert!(entries[0].issues[0].contains("size limit"));
        assert_eq!(fs::read(record).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
}
