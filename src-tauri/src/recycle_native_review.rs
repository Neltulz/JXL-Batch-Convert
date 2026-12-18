//! Read-only inventory of untrusted shell-recycle records. Never resumes actions.
use crate::{output_commit::journal_io::LockedDirectory, source_identity::SourceIdentity};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
};
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    version: u8,
    phase: String,
    source: PathBuf,
    output: PathBuf,
    source_identity: SourceIdentity,
    output_identity: SourceIdentity,
    staging: PathBuf,
    restore_location: String,
    outcome: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub id: String,
    pub disposition: &'static str,
    pub source: Option<PathBuf>,
    pub staging: Option<PathBuf>,
    pub issues: Vec<String>,
}
fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|c| !matches!(c, Component::ParentDir | Component::CurDir))
        && path
            .to_str()
            .is_some_and(|s| s.encode_utf16().count() <= 32767)
}
fn identity_valid(i: &SourceIdentity) -> bool {
    !i.device.is_empty()
        && i.device != "0"
        && !i.inode.is_empty()
        && i.inode != "0"
        && i.sha256.len() == 64
        && i.sha256.bytes().all(|b| b.is_ascii_hexdigit())
}
fn read(dir: &LockedDirectory, path: &Path, id: &str, phase: &str) -> io::Result<Record> {
    let mut bytes = Vec::new();
    dir.read_locked(path)?.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(io::Error::other("Record exceeds limit"));
    }
    let r: Record = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    let expected_dir = format!(".jxl-recycle-{id}");
    if r.version != 1
        || r.phase != phase
        || r.restore_location != "staging"
        || r.outcome != "review-only"
        || !valid_path(&r.source)
        || !valid_path(&r.output)
        || !valid_path(&r.staging)
        || r.source == r.output
        || r.source.file_name() != r.staging.file_name()
        || r.staging
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            != Some(expected_dir.as_str())
        || !identity_valid(&r.source_identity)
        || !identity_valid(&r.output_identity)
    {
        return Err(io::Error::other("Invalid record"));
    }
    Ok(r)
}
/// Records are untrusted display data; referenced paths are never opened.
pub fn enumerate(root: &Path) -> io::Result<Vec<Review>> {
    let dir = LockedDirectory::open(root)?;
    let mut groups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut invalid = Vec::new();
    for (count, entry) in fs::read_dir(root)?.enumerate() {
        if count >= 100000 {
            return Err(io::Error::other("Inventory exceeds limit"));
        }
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(tail) = name.strip_prefix("shell-recycle-") else {
            continue;
        };
        if tail.len() < 38 || !tail.is_char_boundary(36) {
            invalid.push(name.to_owned());
            continue;
        }
        let (id, rest) = tail.split_at(36);
        let phase = rest.strip_prefix('-').and_then(|v| v.strip_suffix(".json"));
        if !uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id)
            || !matches!(
                phase,
                Some(
                    "intent"
                        | "staged-unknown"
                        | "handoff-attempted-unknown"
                        | "shell-returned-unverified"
                )
            )
        {
            invalid.push(name.to_owned());
            continue;
        }
        groups
            .entry(id.to_owned())
            .or_default()
            .insert(phase.unwrap().to_owned());
    }
    let mut result: Vec<Review> = invalid
        .into_iter()
        .map(|id| Review {
            id,
            disposition: "invalid-needs-review",
            source: None,
            staging: None,
            issues: vec!["Invalid record filename".into()],
        })
        .collect();
    for (id, phases) in groups {
        let mut issues = Vec::new();
        let mut intent = None;
        let mut baseline = None;
        for phase in &phases {
            match read(
                &dir,
                &root.join(format!("shell-recycle-{id}-{phase}.json")),
                &id,
                phase,
            ) {
                Ok(mut r) => {
                    if phase == "intent" {
                        intent = Some((r.source.clone(), r.staging.clone()));
                    }
                    r.phase.clear();
                    if let Some(ref b) = baseline {
                        if b != &r {
                            issues.push("Record identities disagree".into());
                        }
                    } else {
                        baseline = Some(r);
                    }
                }
                Err(_) => issues.push(format!("Invalid {phase} record")),
            }
        }
        if !phases.contains("intent") {
            issues.push("Intent missing".into());
        }
        if phases.contains("shell-returned-unverified")
            && !phases.contains("handoff-attempted-unknown")
        {
            issues.push("Handoff record missing".into());
        }
        if phases.contains("handoff-attempted-unknown") && !phases.contains("staged-unknown") {
            issues.push("Staging record missing".into());
        }
        let disposition = if !issues.is_empty() {
            "invalid-needs-review"
        } else if phases.contains("shell-returned-unverified") {
            "shell-returned-unverified"
        } else if phases.contains("handoff-attempted-unknown") {
            "handoff-attempted-unknown"
        } else if phases.contains("staged-unknown") {
            "staged-needs-review"
        } else {
            "interrupted-needs-review"
        };
        let (source, staging) = intent
            .map(|(a, b)| (Some(a), Some(b)))
            .unwrap_or((None, None));
        result.push(Review {
            id,
            disposition,
            source,
            staging,
            issues,
        });
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inventories_interrupted_and_tampered_records_without_touching_paths() {
        let root = std::env::temp_dir().join(format!("jxl-shell-review-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let source = root.join("original.jpg");
        fs::write(&source, b"source").unwrap();
        let stage = root.join(format!(".jxl-recycle-{id}")).join("original.jpg");
        let identity = serde_json::json!({"device":"1","inode":"2","size":6,"modified":"1","changed":"1","sha256":"a".repeat(64)});
        let mut value = serde_json::json!({"version":1,"phase":"intent","source":source,"output":root.join("output.jxl"),"sourceIdentity":identity,"outputIdentity":identity,"staging":stage,"restoreLocation":"staging","outcome":"review-only"});
        fs::write(
            root.join(format!("shell-recycle-{id}-intent.json")),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        assert_eq!(
            enumerate(&root).unwrap()[0].disposition,
            "interrupted-needs-review"
        );
        value["phase"] = "staged-unknown".into();
        fs::write(
            root.join(format!("shell-recycle-{id}-staged-unknown.json")),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        assert_eq!(
            enumerate(&root).unwrap()[0].disposition,
            "staged-needs-review"
        );
        value["phase"] = "handoff-attempted-unknown".into();
        fs::write(
            root.join(format!("shell-recycle-{id}-handoff-attempted-unknown.json")),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        assert_eq!(
            enumerate(&root).unwrap()[0].disposition,
            "handoff-attempted-unknown"
        );
        value["sourceIdentity"]["sha256"] = "b".repeat(64).into();
        fs::write(
            root.join(format!("shell-recycle-{id}-handoff-attempted-unknown.json")),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        assert_eq!(
            enumerate(&root).unwrap()[0].disposition,
            "invalid-needs-review"
        );
        assert_eq!(fs::read(source).unwrap(), b"source");
        fs::remove_dir_all(root).unwrap();
    }
}
