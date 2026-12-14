//! Read-only, advisory original-move recovery. Observations never authorize or
//! trigger an action, and can become stale as soon as handles are released.
use crate::{
    output_commit::journal_io::LockedDirectory,
    source_identity::{same_verified_output, SourceIdentity, SourceSnapshot},
};
use serde::Deserialize;
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
    BeforeMove,
    AfterMove,
    Uncertain,
}

/// Values must come from trusted independently retained conversion/action state,
/// not from the journal being assessed.
pub struct ExpectedMove<'a> {
    pub id: &'a str,
    pub source: &'a Path,
    pub destination: &'a Path,
    pub output: &'a Path,
    pub source_identity: &'a SourceIdentity,
    pub output_identity: &'a SourceIdentity,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    version: u8,
    id: String,
    source: PathBuf,
    destination: PathBuf,
    output: PathBuf,
    source_identity: SourceIdentity,
    output_identity: SourceIdentity,
    phase: String,
}

fn matches(record: &Record, expected: &ExpectedMove<'_>, phase: &str) -> bool {
    record.version == 1
        && record.id == expected.id
        && record.source == expected.source
        && record.destination == expected.destination
        && record.output == expected.output
        && record.source_identity == *expected.source_identity
        && record.output_identity == *expected.output_identity
        && record.phase == phase
}
fn read_record(directory: &LockedDirectory, path: &Path) -> io::Result<Record> {
    let file = directory.read_locked(path)?;
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Action record too large",
        ));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid action record"))
}
fn observed(path: &Path, cancel: &AtomicBool) -> io::Result<Option<SourceSnapshot>> {
    match SourceSnapshot::capture(path, cancel) {
        Ok(snapshot) => Ok(Some(snapshot)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Locks ancestor directories and keeps any observed files open while checking
/// them. Missing names can be recreated concurrently, so results are advisory.
pub fn assess(intent_path: &Path, expected: &ExpectedMove<'_>, cancel: &AtomicBool) -> Observation {
    fn inner(path: &Path, e: &ExpectedMove<'_>, cancel: &AtomicBool) -> io::Result<Observation> {
        if !uuid::Uuid::parse_str(e.id).is_ok_and(|v| v.to_string() == e.id)
            || !e.source.is_absolute()
            || !e.destination.is_absolute()
            || !e.output.is_absolute()
            || e.source == e.destination
            || e.source == e.output
            || e.destination == e.output
            || path.file_name().and_then(|v| v.to_str())
                != Some(format!("{}.move-intent.json", e.id).as_str())
        {
            return Ok(Observation::Uncertain);
        }
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("Missing journal directory"))?;
        let journal = LockedDirectory::open(dir)?;
        let _source_parent = LockedDirectory::open(
            e.source
                .parent()
                .ok_or_else(|| io::Error::other("Missing source parent"))?,
        )?;
        let _destination_parent = LockedDirectory::open(
            e.destination
                .parent()
                .ok_or_else(|| io::Error::other("Missing destination parent"))?,
        )?;
        let _output_parent = LockedDirectory::open(
            e.output
                .parent()
                .ok_or_else(|| io::Error::other("Missing output parent"))?,
        )?;
        if !matches(&read_record(&journal, path)?, e, "intent") {
            return Ok(Observation::Uncertain);
        }
        let completion = dir.join(format!("{}.move-complete.json", e.id));
        let complete = match read_record(&journal, &completion) {
            Ok(record) if matches(&record, e, "complete") => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            _ => return Ok(Observation::Uncertain),
        };
        let source = observed(e.source, cancel)?;
        let destination = observed(e.destination, cancel)?;
        let output = observed(e.output, cancel)?;
        let Some(output) = output else {
            return Ok(Observation::Uncertain);
        };
        if !same_verified_output(&output.identity, e.output_identity) {
            return Ok(Observation::Uncertain);
        }
        let state = match (&source, &destination) {
            (Some(s), None) if s.identity == *e.source_identity && !complete => {
                Observation::BeforeMove
            }
            (None, Some(d)) if same_verified_output(&d.identity, e.source_identity) => {
                Observation::AfterMove
            }
            _ => Observation::Uncertain,
        };
        if let Some(s) = source {
            s.assert_unchanged(cancel)?;
        }
        if let Some(d) = destination {
            d.assert_unchanged(cancel)?;
        }
        output.assert_unchanged(cancel)?;
        Ok(state)
    }
    inner(intent_path, expected, cancel).unwrap_or(Observation::Uncertain)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn observes_interruption_before_and_after_rename_without_acting() {
        let root = std::env::temp_dir().join(format!("jxl-recovery-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let destination = root.join("moved.png");
        let output = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        fs::write(&output, b"verified output").unwrap();
        let cancel = AtomicBool::new(false);
        let source_id = SourceSnapshot::capture(&source, &cancel)
            .unwrap()
            .identity
            .clone();
        let output_id = SourceSnapshot::capture(&output, &cancel)
            .unwrap()
            .identity
            .clone();
        let id = uuid::Uuid::new_v4().to_string();
        let intent = root.join(format!("{id}.move-intent.json"));
        let expected = ExpectedMove {
            id: &id,
            source: &source,
            destination: &destination,
            output: &output,
            source_identity: &source_id,
            output_identity: &output_id,
        };
        let record = serde_json::json!({"version":1,"id":id,"source":source,"destination":destination,"output":output,"sourceIdentity":source_id,"outputIdentity":output_id,"phase":"intent"});
        fs::write(&intent, serde_json::to_vec(&record).unwrap()).unwrap();
        assert_eq!(assess(&intent, &expected, &cancel), Observation::BeforeMove);
        fs::rename(&source, &destination).unwrap();
        assert_eq!(assess(&intent, &expected, &cancel), Observation::AfterMove);
        assert_eq!(fs::read(&destination).unwrap(), b"original");
        fs::write(&source, b"other").unwrap();
        assert_eq!(assess(&intent, &expected, &cancel), Observation::Uncertain);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_forged_intent_without_touching_files() {
        let root = std::env::temp_dir().join(format!("jxl-recovery-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let destination = root.join("moved.png");
        let output = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        fs::write(&output, b"verified").unwrap();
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
        let intent = root.join(format!("{id}.move-intent.json"));
        let expected = ExpectedMove {
            id: &id,
            source: &source,
            destination: &destination,
            output: &output,
            source_identity: &s,
            output_identity: &o,
        };
        fs::write(&intent, b"{}").unwrap();
        assert_eq!(assess(&intent, &expected, &cancel), Observation::Uncertain);
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert!(!destination.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
