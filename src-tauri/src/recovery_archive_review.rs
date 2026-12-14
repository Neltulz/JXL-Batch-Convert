//! Explicit read-only archive review. Does not recover files or change settings.
use crate::{
    recovery_archive_selection::{ArchiveGrants, SelectedArchive},
    settings_commands::SettingsService,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::Duration,
};
use tauri::{State, WebviewWindow};

static WORKER: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveReview {
    token: String,
    entries: Vec<crate::queue_recovery::Entry>,
}

fn review(
    root: &Path,
    id: &str,
    grants: &ArchiveGrants,
    cancel: &AtomicBool,
) -> io::Result<ArchiveReview> {
    let archive = SelectedArchive::open(root, id, None, cancel)?;
    let assessment =
        crate::queue_recovery::assess(archive.verified_bytes(cancel)?, &HashMap::new())?;
    archive.verified_bytes(cancel)?;
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::other("Review cancelled"));
    }
    let token = grants.issue(id, archive.identity().clone())?;
    Ok(ArchiveReview {
        token,
        entries: assessment.entries,
    })
}

#[tauri::command]
pub async fn review_archived_queue(
    id: String,
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    grants: State<'_, Arc<ArchiveGrants>>,
) -> Result<ArchiveReview, String> {
    if !crate::batch_adapter::trusted_url(
        window.label(),
        &window.url().map_err(|_| "Untrusted window.")?,
    ) {
        return Err("Untrusted window.".into());
    }
    if !uuid::Uuid::parse_str(&id).is_ok_and(|v| v.to_string() == id) {
        return Err("Invalid archive ID.".into());
    }
    let root = service.directory().to_owned();
    let grants = Arc::clone(&grants);
    let worker_grants = Arc::clone(&grants);
    let permit = WORKER
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(1)))
        .clone()
        .try_acquire_owned()
        .map_err(|_| "Another archive review is running.")?;
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let mut task = tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        review(&root, &id, &worker_grants, &worker_cancel)
    });
    match tokio::time::timeout(Duration::from_secs(120), &mut task).await {
        Ok(Ok(Ok(value))) => Ok(value),
        Ok(_) => Err("Archive could not be reviewed safely.".into()),
        Err(_) => {
            cancel.store(true, Ordering::Release);
            if let Ok(Ok(value)) = task.await {
                grants.revoke(&value.token);
            }
            Err("Archive review timed out.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_grant_refers_to_exact_reviewed_content_and_preserves_archive() {
        let root =
            std::env::temp_dir().join(format!("jxl-archive-review-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let path = root.join(format!("batch-queue.json.archived-{id}.json"));
        let bytes=serde_json::to_vec(&serde_json::json!({"version":1,"settings":crate::settings::Settings::defaults("",4),"files":[],"states":{},"modified":{}})).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let grants = ArchiveGrants::default();
        let cancel = AtomicBool::new(false);
        let reviewed = review(&root, &id, &grants, &cancel).unwrap();
        assert!(reviewed.entries.is_empty());
        assert_eq!(
            grants
                .open(&root, &reviewed.token, &cancel)
                .unwrap()
                .verified_bytes(&cancel)
                .unwrap(),
            bytes
        );
        assert!(grants.open(&root, &reviewed.token, &cancel).is_err());
        let stale = review(&root, &id, &grants, &cancel).unwrap();
        std::fs::write(&path, b"changed").unwrap();
        assert!(grants.open(&root, &stale.token, &cancel).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"changed");
        assert!(review(&root, "../invalid", &grants, &cancel).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
