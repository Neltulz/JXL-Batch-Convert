//! Explicit, read-only assessment of an Electron checkpoint selected by a
//! trusted caller. This does not import, copy, alter, archive or resume files.
//!
//! Electron identities have no content hash. They are never accepted as proof
//! that a source is unchanged; subsequent recovery requires separate trusted
//! held-handle inspection and an explicit user action.
use crate::{
    checkpoint::Checkpoint,
    output_commit::journal_io::LockedDirectory,
    queue_recovery::{self, Assessment},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

const MAX_CHECKPOINT_BYTES: u64 = 64 * 1024 * 1024;

pub struct ElectronQueueAssessment {
    pub source_path: PathBuf,
    pub archived: bool,
    pub assessment: Assessment,
    /// Preserved for later validation and display; these raw values must not
    /// be sent to the UI or used to authorize filesystem actions as-is.
    pub untrusted_results: BTreeMap<String, Value>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn classify_name(path: &Path) -> io::Result<bool> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("Invalid checkpoint filename"))?;
    if name == "batch-queue.json" {
        return Ok(false);
    }
    let id = name
        .strip_prefix("batch-queue.json.archived-")
        .and_then(|name| name.strip_suffix(".json"))
        .ok_or_else(|| invalid("Unsupported checkpoint filename"))?;
    if !uuid::Uuid::parse_str(id).is_ok_and(|value| value.to_string() == id) {
        return Err(invalid("Invalid archive identifier"));
    }
    Ok(true)
}

pub fn assess_electron_queue(path: &Path) -> io::Result<ElectronQueueAssessment> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(invalid("Checkpoint path must be absolute and unambiguous"));
    }
    let archived = classify_name(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Checkpoint directory missing"))?;
    let directory = LockedDirectory::open(parent)?;
    let file = directory.read_locked(path)?;
    if file.metadata()?.len() > MAX_CHECKPOINT_BYTES {
        return Err(invalid("Checkpoint exceeds import size limit"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_CHECKPOINT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_CHECKPOINT_BYTES {
        return Err(invalid("Checkpoint exceeds import size limit"));
    }
    let assessment = queue_recovery::assess(&bytes, &HashMap::new())?;
    let checkpoint: Checkpoint =
        serde_json::from_slice(&bytes).map_err(|_| invalid("Invalid checkpoint"))?;
    checkpoint.validate()?;
    Ok(ElectronQueueAssessment {
        source_path: path.to_path_buf(),
        archived,
        assessment,
        untrusted_results: checkpoint.results,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{queue_recovery::Disposition, settings::Settings};
    use serde_json::json;
    use std::fs;
    fn dir() -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("jxl-electron-queue-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        path
    }
    fn fixture(root: &Path, state: &str) -> Value {
        let id = uuid::Uuid::new_v4().to_string();
        json!({"version":1,"settings":serde_json::to_value(Settings::defaults("",4)).unwrap(),"files":[{"id":id,"path":root.join("source.png"),"name":"source.png","directory":root,"extension":".png","size":2}],"states":{id.clone():state},"modified":{id.clone():0},"identities":{id:{"device":"2","inode":"3","size":"2","modified":"4","changed":"5"}}})
    }
    #[test]
    fn current_and_archived_queues_are_read_only_and_unverified() {
        let root = dir();
        for (filename, state, archived) in [
            ("batch-queue.json".to_string(), "pending", false),
            (
                format!("batch-queue.json.archived-{}.json", uuid::Uuid::new_v4()),
                "active",
                true,
            ),
        ] {
            let path = root.join(filename);
            let bytes = serde_json::to_vec(&fixture(&root, state)).unwrap();
            fs::write(&path, &bytes).unwrap();
            let result = assess_electron_queue(&path).unwrap();
            assert_eq!(result.source_path, path);
            assert_eq!(result.archived, archived);
            assert_eq!(
                result.assessment.entries[0].disposition,
                Disposition::IdentityUnverified
            );
            assert_eq!(
                serde_json::to_value(result.assessment.conservative_settings).unwrap()
                    ["originalAction"],
                "keep"
            );
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert!(!root.join("source.png").exists());
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_queue_and_unknown_names_fail_without_changes() {
        let root = dir();
        let path = root.join("batch-queue.json");
        fs::write(&path, b"broken").unwrap();
        assert!(assess_electron_queue(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"broken");
        assert!(
            assess_electron_queue(&root.join("batch-queue.json.archived-unknown.json")).is_err()
        );
        assert!(assess_electron_queue(Path::new("batch-queue.json")).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn locked_source_is_not_changed_or_read() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = dir();
        let path = root.join("batch-queue.json");
        let bytes = serde_json::to_vec(&fixture(&root, "pending")).unwrap();
        fs::write(&path, &bytes).unwrap();
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(assess_electron_queue(&path).is_err());
        drop(locked);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn oversized_checkpoint_is_rejected_and_preserved() {
        let root = dir();
        let path = root.join("batch-queue.json");
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_CHECKPOINT_BYTES + 1).unwrap();
        drop(file);
        assert!(assess_electron_queue(&path).is_err());
        assert_eq!(fs::metadata(&path).unwrap().len(), MAX_CHECKPOINT_BYTES + 1);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn retains_results_as_untrusted_values_without_executing_them() {
        let root = dir();
        let path = root.join("batch-queue.json");
        let mut checkpoint = fixture(&root, "succeeded");
        let id = checkpoint["files"][0]["id"].as_str().unwrap().to_owned();
        checkpoint["results"] = json!({id.clone():{"name":"source.png","status":"success","outputPath":root.join("output.jxl")}});
        let bytes = serde_json::to_vec(&checkpoint).unwrap();
        fs::write(&path, &bytes).unwrap();
        let result = assess_electron_queue(&path).unwrap();
        assert_eq!(result.untrusted_results[&id]["status"], "success");
        assert_eq!(
            result.assessment.entries[0].disposition,
            Disposition::CompletedForReview
        );
        assert!(!root.join("output.jxl").exists());
        assert_eq!(fs::read(path).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
}
