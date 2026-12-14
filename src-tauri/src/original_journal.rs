//! Durable, review-only original-file journal foundation.
//!
//! Journal records are untrusted data and never authorize filesystem actions.
//! In particular, reading this journal does not resume an interrupted action.

use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAX_RECORD_BYTES: u64 = 1024 * 1024;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}
fn validate_record(id: &str, value: &Value) -> io::Result<()> {
    if !valid_id(id)
        || value.get("version").and_then(Value::as_u64) != Some(1)
        || value.get("id").and_then(Value::as_str) != Some(id)
        || !["fileId", "sourcePath", "outputPath", "message"]
            .iter()
            .all(|key| value.get(key).and_then(Value::as_str).is_some())
        || !value
            .get("reasons")
            .and_then(Value::as_array)
            .is_some_and(|v| v.iter().all(Value::is_string))
        || !matches!(
            value.get("conversion").and_then(Value::as_str),
            Some("encoding" | "committed" | "failed" | "cancelled")
        )
        || !matches!(
            value.get("action").and_then(Value::as_str),
            Some("keep" | "move" | "archive" | "recycle" | "delete")
        )
        || !matches!(
            value.get("phase").and_then(Value::as_str),
            Some("planned" | "verified" | "action-intent" | "destination-written" | "complete")
        )
        || !matches!(
            value.get("status").and_then(Value::as_str),
            Some(
                "pending"
                    | "kept"
                    | "moved"
                    | "archived"
                    | "recycled"
                    | "deleted"
                    | "blocked"
                    | "failed"
            )
        )
    {
        return Err(invalid("Invalid original journal record"));
    }
    Ok(())
}

/// A review contains untrusted metadata only; callers must independently
/// validate source and output identities before offering any manual action.
#[derive(Debug)]
pub struct Review {
    pub record: Value,
    pub interrupted: bool,
}

pub struct OriginalJournal {
    directory: PathBuf,
    lock: Mutex<()>,
}
impl OriginalJournal {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            lock: Mutex::new(()),
        }
    }
    fn record_path(&self, id: &str) -> io::Result<PathBuf> {
        if !valid_id(id) {
            return Err(invalid("Invalid journal identifier"));
        }
        Ok(self.directory.join(format!("{id}.json")))
    }
    fn ensure_directory(&self) -> io::Result<()> {
        fs::create_dir_all(&self.directory)?;
        let metadata = fs::symlink_metadata(&self.directory)?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(invalid("Invalid journal directory"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(invalid("Journal directory is a reparse point"));
            }
        }
        Ok(())
    }
    /// Reads and validates a bounded regular record. It cannot authorize retry.
    pub fn read(&self, id: &str) -> io::Result<Value> {
        read_record(&self.record_path(id)?, id)
    }
    /// Flushes a uniquely named temporary record before atomic replacement.
    pub fn write(&self, record: &Value) -> io::Result<()> {
        let id = record
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("Missing identifier"))?;
        validate_record(id, record)?;
        let bytes = serde_json::to_vec(record).map_err(|e| invalid(&e.to_string()))?;
        if bytes.len() as u64 > MAX_RECORD_BYTES {
            return Err(invalid("Journal record too large"));
        }
        let _guard = self
            .lock
            .lock()
            .map_err(|_| io::Error::other("Journal lock poisoned"))?;
        self.ensure_directory()?;
        let destination = self.record_path(id)?;
        match fs::symlink_metadata(&destination) {
            Ok(_) => {
                read_record(&destination, id)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let temp = self
            .directory
            .join(format!("{id}.{}.tmp", uuid::Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, &destination)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
    /// Dismissals are markers only; neither records nor source files are removed.
    pub fn dismiss(&self, ids: &[String]) -> io::Result<()> {
        if !ids.iter().all(|id| valid_id(id)) {
            return Err(invalid("Invalid journal identifier"));
        }
        let _guard = self
            .lock
            .lock()
            .map_err(|_| io::Error::other("Journal lock poisoned"))?;
        self.ensure_directory()?;
        for id in ids {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.directory.join(format!("{id}.dismissed")))
            {
                Ok(mut f) => {
                    f.write_all(b"dismissed")?;
                    f.sync_all()?;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    /// Lists review records only. No original action is attempted on recovery.
    pub fn recover(&self) -> io::Result<Vec<Review>> {
        let entries = match fs::read_dir(&self.directory) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut reviews = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            if !valid_id(id) || self.directory.join(format!("{id}.dismissed")).exists() {
                continue;
            }
            let Ok(record) = read_record(&entry.path(), id) else {
                continue;
            };
            let interrupted = record["phase"] != "complete";
            if !interrupted
                && record["status"] == "kept"
                && record["reasons"].as_array().is_some_and(Vec::is_empty)
            {
                continue;
            }
            reviews.push(Review {
                record,
                interrupted,
            });
        }
        Ok(reviews)
    }
}

fn read_record(path: &Path, id: &str) -> io::Result<Value> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > MAX_RECORD_BYTES
    {
        return Err(invalid("Invalid journal file"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(invalid("Journal file is a reparse point"));
        }
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(invalid("Journal record too large"));
    }
    let record: Value = serde_json::from_slice(&bytes).map_err(|e| invalid(&e.to_string()))?;
    validate_record(id, &record)?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const ID: &str = "00000000-0000-4000-8000-000000000001";
    fn fixture() -> Value {
        json!({"id":ID,"version":1,"fileId":"file1","sourcePath":"source.png","outputPath":"output.jxl","message":"waiting","reasons":["protected"],"status":"kept","conversion":"committed","action":"delete","phase":"action-intent"})
    }
    fn dir() -> PathBuf {
        let p = std::env::temp_dir().join(format!("jxl-journal-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&p).unwrap();
        p
    }
    #[test]
    fn interruption_only_produces_review_and_preserves_files() {
        let d = dir();
        let source = d.join("original");
        fs::write(&source, b"original").unwrap();
        let journal = OriginalJournal::new(d.join("journal"));
        journal.write(&fixture()).unwrap();
        let reviews = journal.recover().unwrap();
        assert_eq!(reviews.len(), 1);
        assert!(reviews[0].interrupted);
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn dismissal_persists_without_deleting_record() {
        let d = dir();
        let journal = OriginalJournal::new(d.join("journal"));
        journal.write(&fixture()).unwrap();
        journal.dismiss(&[ID.into()]).unwrap();
        journal.dismiss(&[ID.into()]).unwrap();
        assert!(journal.recover().unwrap().is_empty());
        assert_eq!(journal.read(ID).unwrap(), fixture());
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn invalid_records_and_ids_are_never_overwritten() {
        let d = dir();
        let journal = OriginalJournal::new(d.clone());
        fs::write(d.join(format!("{ID}.json")), b"invalid").unwrap();
        assert!(journal.write(&fixture()).is_err());
        assert_eq!(fs::read(d.join(format!("{ID}.json"))).unwrap(), b"invalid");
        assert!(journal.dismiss(&["../other".into()]).is_err());
        assert!(journal.recover().unwrap().is_empty());
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn update_is_durable_and_uninteresting_kept_records_are_hidden() {
        let d = dir();
        let journal = OriginalJournal::new(d.clone());
        let mut value = fixture();
        journal.write(&value).unwrap();
        value["phase"] = "complete".into();
        value["action"] = "keep".into();
        value["reasons"] = json!([]);
        journal.write(&value).unwrap();
        assert_eq!(OriginalJournal::new(d.clone()).read(ID).unwrap(), value);
        assert!(journal.recover().unwrap().is_empty());
        fs::remove_dir_all(d).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn locked_file_preserves_existing_record() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = dir();
        let journal = OriginalJournal::new(d.clone());
        let old = fixture();
        journal.write(&old).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(d.join(format!("{ID}.json")))
            .unwrap();
        let mut new = old.clone();
        new["phase"] = "complete".into();
        assert!(journal.write(&new).is_err());
        drop(lock);
        assert_eq!(journal.read(ID).unwrap(), old);
        fs::remove_dir_all(d).unwrap();
    }
}
