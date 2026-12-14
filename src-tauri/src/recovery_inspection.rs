//! Read-only, single-entry checkpoint inspection. Never resumes work or registers files.
use crate::{
    output_commit::journal_io::LockedDirectory,
    queue_recovery::{self, Observation},
    settings_commands::SettingsService,
    source_identity::SourceSnapshot,
};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::Duration,
};
use tauri::{State, WebviewWindow};
static WORKER: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();

fn inspect(directory: &Path, id: &str, cancel: &AtomicBool) -> io::Result<serde_json::Value> {
    if !uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid recovery ID",
        ));
    }
    let guard = LockedDirectory::open(directory)?;
    let checkpoint_path = directory.join("batch-queue.json");
    if fs::metadata(&checkpoint_path)?.len() > 64 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Checkpoint exceeds limit",
        ));
    }
    let checkpoint_snapshot = SourceSnapshot::capture(&checkpoint_path, cancel)?;
    let mut bytes = Vec::new();
    guard
        .read_locked(&checkpoint_path)?
        .take(64 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Checkpoint exceeds limit",
        ));
    }
    // Validate the entire untrusted checkpoint before opening the selected path.
    let assessment = queue_recovery::assess(&bytes, &HashMap::new())?;
    let entry = assessment
        .entries
        .iter()
        .find(|e| e.id == id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Recovery entry not found"))?;
    let path = Path::new(&entry.path);
    let mut observations = HashMap::new();
    // Five-field Electron-compatible identities lack a content hash. They may
    // be displayed, but cannot establish the exact source for recovery.
    let checkpoint: serde_json::Value = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    let has_content_identity = checkpoint["identities"]
        .get(id)
        .and_then(serde_json::Value::as_object)
        .is_some_and(|identity| {
            identity.len() == 6
                && identity
                    .get("sha256")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        });
    if !cancel.load(Ordering::Acquire)
        && has_content_identity
        && crate::input_validation::check_path_components(path).is_ok()
        && fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 512 * 1024 * 1024)
    {
        if let Ok(snapshot) = SourceSnapshot::capture(path, cancel) {
            if snapshot.assert_unchanged(cancel).is_ok() {
                observations.insert(
                    id.to_owned(),
                    Observation {
                        path: entry.path.clone(),
                        identity: snapshot.identity,
                    },
                );
            }
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Recovery inspection cancelled",
        ));
    }
    checkpoint_snapshot.assert_unchanged(cancel)?;
    let refreshed = queue_recovery::assess(&bytes, &observations)?;
    let selected = refreshed
        .entries
        .into_iter()
        .find(|e| e.id == id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Recovery entry not found"))?;
    serde_json::to_value(selected).map_err(io::Error::other)
}

#[tauri::command]
pub async fn inspect_recovery_entry(
    id: String,
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
) -> Result<serde_json::Value, String> {
    if window.label() != "main"
        || !crate::batch_adapter::trusted_url(
            window.label(),
            &window.url().map_err(|_| "Untrusted window.")?,
        )
    {
        return Err("Untrusted window.".into());
    }
    let directory = service.directory().to_owned();
    let permit = WORKER
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(1)))
        .clone()
        .try_acquire_owned()
        .map_err(|_| "Another recovery inspection is still running.")?;
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let task = tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        inspect(&directory, &id, &worker_cancel)
    });
    match tokio::time::timeout(Duration::from_secs(120), task).await {
        Ok(Ok(Ok(value))) => Ok(value),
        Ok(_) => Err("Recovery entry could not be inspected safely.".into()),
        Err(_) => {
            cancel.store(true, Ordering::Release);
            Err("Recovery inspection timed out.".into())
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn inspects_only_checkpoint_entry_without_mutation_or_resumption() {
        let root =
            std::env::temp_dir().join(format!("jxl-inspect-recovery-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"owned source").unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let cancel = AtomicBool::new(false);
        let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let checkpoint = serde_json::json!({"version":1,"settings":crate::settings::Settings::defaults("",4),"files":[{"id":id,"path":source,"name":"source.png","directory":root,"extension":".png","size":identity.size}],"states":{id.clone():"pending"},"modified":{id.clone():0},"identities":{id.clone():identity}});
        let bytes = serde_json::to_vec(&checkpoint).unwrap();
        fs::write(root.join("batch-queue.json"), &bytes).unwrap();
        let result = inspect(&root, &id, &cancel).unwrap();
        assert_eq!(result["disposition"], "pendingNeedsApproval");
        assert_eq!(fs::read(root.join("batch-queue.json")).unwrap(), bytes);
        assert_eq!(fs::read(&source).unwrap(), b"owned source");
        let mut legacy = checkpoint.clone();
        let legacy_identity = legacy["identities"][&id].as_object_mut().unwrap();
        legacy_identity.remove("sha256");
        legacy_identity.insert("size".into(), serde_json::json!(identity.size.to_string()));
        let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
        fs::write(root.join("batch-queue.json"), &legacy_bytes).unwrap();
        assert_eq!(
            inspect(&root, &id, &cancel).unwrap()["disposition"],
            "identityUnverified"
        );
        assert_eq!(
            fs::read(root.join("batch-queue.json")).unwrap(),
            legacy_bytes
        );
        fs::write(root.join("batch-queue.json"), &bytes).unwrap();
        assert!(inspect(&root, &uuid::Uuid::new_v4().to_string(), &cancel).is_err());
        fs::write(&source, b"changed file").unwrap();
        assert_eq!(
            inspect(&root, &id, &cancel).unwrap()["disposition"],
            "identityUnverified"
        );
        assert_eq!(fs::read(&source).unwrap(), b"changed file");
        assert_eq!(fs::read(root.join("batch-queue.json")).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
}
