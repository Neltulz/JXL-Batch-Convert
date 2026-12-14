//! Untrusted, read-only delete-journal inventory. It never authorizes or resumes deletion.
use crate::{output_commit::journal_io::LockedDirectory, source_identity::SourceIdentity};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
};
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    version: u8,
    id: String,
    phase: String,
    source: PathBuf,
    output: PathBuf,
    source_identity: SourceIdentity,
    output_identity: SourceIdentity,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteReview {
    pub id: String,
    pub disposition: &'static str,
    pub source_path: Option<PathBuf>,
    pub output_path: Option<PathBuf>,
    pub issues: Vec<String>,
}
fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|v| !matches!(v, Component::ParentDir | Component::CurDir))
        && path
            .to_str()
            .is_some_and(|v| v.encode_utf16().count() <= 32767)
}
fn valid_identity(value: &SourceIdentity) -> bool {
    !value.device.is_empty()
        && value.device != "0"
        && !value.inode.is_empty()
        && value.inode != "0"
        && value.sha256.len() == 64
        && value.sha256.bytes().all(|b| b.is_ascii_hexdigit())
}
fn read(dir: &LockedDirectory, path: &Path, id: &str, phase: &str) -> io::Result<Record> {
    let file = dir.read_locked(path)?;
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(io::Error::other("Delete record too large"));
    }
    let value: Record = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if value.version != 1
        || value.id != id
        || value.phase != phase
        || !valid_path(&value.source)
        || !valid_path(&value.output)
        || value.source == value.output
        || !valid_identity(&value.source_identity)
        || !valid_identity(&value.output_identity)
    {
        return Err(io::Error::other("Invalid delete record"));
    }
    Ok(value)
}
/// Records and paths are untrusted display data. No file named by a record is opened.
pub fn enumerate(journal: &Path) -> io::Result<Vec<DeleteReview>> {
    let dir = LockedDirectory::open(journal)?;
    let mut ids = std::collections::BTreeSet::new();
    let mut invalid = Vec::new();
    let mut seen = 0;
    for item in fs::read_dir(journal)? {
        seen += 1;
        if seen > 100000 {
            return Err(io::Error::other("Delete inventory exceeds limit"));
        }
        let item = item?;
        let n = item.file_name();
        let Some(n) = n.to_str() else { continue };
        let Some(id) = n
            .strip_suffix(".delete-intent.json")
            .or_else(|| n.strip_suffix(".delete-complete.json"))
        else {
            continue;
        };
        if uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
            ids.insert(id.to_owned());
        } else {
            invalid.push(n.to_owned());
        }
    }
    let mut entries: Vec<_> = invalid
        .into_iter()
        .map(|id| DeleteReview {
            id,
            disposition: "invalid-needs-review",
            source_path: None,
            output_path: None,
            issues: vec!["Invalid delete record filename".into()],
        })
        .collect();
    for id in ids {
        let mut issues = Vec::new();
        let intent = match read(
            &dir,
            &journal.join(format!("{id}.delete-intent.json")),
            &id,
            "intent",
        ) {
            Ok(v) => Some(v),
            Err(_) => {
                issues.push("Intent unavailable or invalid".into());
                None
            }
        };
        let completion = match read(
            &dir,
            &journal.join(format!("{id}.delete-complete.json")),
            &id,
            "complete",
        ) {
            Ok(v) => Some(v),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(_) => {
                issues.push("Completion unavailable or invalid".into());
                None
            }
        };
        if let (Some(a), Some(b)) = (&intent, &completion) {
            if a.source != b.source
                || a.output != b.output
                || a.source_identity != b.source_identity
                || a.output_identity != b.output_identity
            {
                issues.push("Intent and completion disagree".into());
            }
        }
        let disposition = if !issues.is_empty() || intent.is_none() {
            "invalid-needs-review"
        } else if completion.is_some() {
            "completed-needs-review"
        } else {
            "interrupted-needs-review"
        };
        let (source_path, output_path) = intent
            .map(|v| (Some(v.source), Some(v.output)))
            .unwrap_or((None, None));
        entries.push(DeleteReview {
            id,
            disposition,
            source_path,
            output_path,
            issues,
        });
    }
    Ok(entries)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn interrupted_and_duplicate_records_never_resume_deletion() {
        let root =
            std::env::temp_dir().join(format!("jxl-delete-recovery-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let output = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        fs::write(&output, b"output").unwrap();
        let cancel = AtomicBool::new(false);
        let sid = crate::source_identity::SourceSnapshot::capture(&source, &cancel)
            .unwrap()
            .identity
            .clone();
        let oid = crate::source_identity::SourceSnapshot::capture(&output, &cancel)
            .unwrap()
            .identity
            .clone();
        let id = uuid::Uuid::new_v4().to_string();
        let intent = serde_json::json!({"version":1,"id":id,"phase":"intent","source":source,"output":output,"sourceIdentity":sid,"outputIdentity":oid});
        let path = root.join(format!("{id}.delete-intent.json"));
        fs::write(&path, serde_json::to_vec(&intent).unwrap()).unwrap();
        let entries = enumerate(&root).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].disposition, "interrupted-needs-review");
        assert_eq!(fs::read(&source).unwrap(), b"original");
        let mut duplicated = serde_json::to_string(&intent).unwrap();
        duplicated.insert_str(1, "\"phase\":\"complete\",");
        fs::write(&path, duplicated).unwrap();
        assert_eq!(
            enumerate(&root).unwrap()[0].disposition,
            "invalid-needs-review"
        );
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read(&output).unwrap(), b"output");
        fs::remove_dir_all(root).unwrap();
    }
}
