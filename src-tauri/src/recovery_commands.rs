//! Explicit, feature-gated recovery. Never starts conversion or changes settings.
use crate::{
    batch_adapter::BatchAdapter,
    checkpoint_archive::{self, ArchiveOutcome},
    recovery_handoff,
    settings_commands::SettingsService,
    source_identity::SourceSnapshot,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::Duration,
};
use tauri::{State, WebviewWindow};
static WORKER: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();

// Recovered identities currently live only in the in-memory catalog. Until
// those restrictions survive restart and every way of re-adding an alias,
// handing files back to the queue could permit unsafe original actions.
pub(crate) fn recovery_policy_is_durable(root: &std::path::Path) -> bool {
    !crate::recovered_registry::requires_global_safe_policy(root)
}

pub(crate) fn trusted(window: &WebviewWindow) -> Result<(), String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if !crate::batch_adapter::trusted_url(window.label(), &url) {
        return Err("Untrusted window.".into());
    }
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RegistryMigrationChoice {
    AcknowledgeUnknownHistory,
}

#[tauri::command]
pub async fn initialize_recovery_registry(
    choice: RegistryMigrationChoice,
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    adapter: State<'_, BatchAdapter>,
) -> Result<String, String> {
    trusted(&window)?;
    match choice {
        RegistryMigrationChoice::AcknowledgeUnknownHistory => {}
    }
    let root = service.directory().to_owned();
    let (coordinator, _, _) = adapter.move_dependencies();
    run(Duration::from_secs(120), move |_| {
        let _gate = coordinator.lock_for_original_action().map_err(|_| "A batch or original action is active.")?;
        let _admission = crate::admission_lease::acquire(&root).map_err(|_| "Another batch, recovery, or original action is active.")?;
        crate::recovered_registry::initialize_legacy(&root).map_err(|_| "Registry could not be initialized. Existing or incomplete records were retained for review.")?;
        Ok("legacy-history-unresolved".into())
    }).await
}
pub(crate) async fn run<T: Send + 'static>(
    timeout: Duration,
    operation: impl FnOnce(Arc<AtomicBool>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let permit = WORKER
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(1)))
        .clone()
        .try_acquire_owned()
        .map_err(|_| "Another recovery operation is still running.")?;
    let cancel = Arc::new(AtomicBool::new(false));
    let child = Arc::clone(&cancel);
    let mut task = tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        operation(child)
    });
    match tokio::time::timeout(timeout, &mut task).await {
        Ok(result) => result.map_err(|_| "Recovery worker failed.".to_owned())?,
        Err(_) => {
            cancel.store(true, Ordering::Release);
            // Wait for the worker: it may already have committed a catalog
            // handoff or archive rename, and its result must not be hidden.
            task.await
                .map_err(|_| "Recovery worker failed; inspect retained records.".to_owned())?
        }
    }
}

#[tauri::command]
pub async fn recover_queue(
    include_interrupted: Option<bool>,
    exclude_ids: Option<Vec<String>>,
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    adapter: State<'_, BatchAdapter>,
) -> Result<Value, String> {
    trusted(&window)?;
    if !recovery_policy_is_durable(service.directory()) {
        return Err("Queue recovery is unavailable until recovered-file safety restrictions can be preserved across application restarts. The checkpoint has been retained for review.".into());
    }
    let exclude_ids = exclude_ids.unwrap_or_default();
    if exclude_ids.len() > 10_000 {
        return Err("Invalid existing file selection.".into());
    }
    let excluded: std::collections::HashSet<_> = exclude_ids.into_iter().collect();
    if excluded.len() > 10_000 || excluded.iter().any(|id| uuid::Uuid::parse_str(id).is_err()) {
        return Err("Invalid existing file selection.".into());
    }
    let root = service.directory().to_owned();
    let (coordinator, catalog, _) = adapter.move_dependencies();
    run(Duration::from_secs(120), move |cancel| {
        let _gate = coordinator
            .lock_for_original_action()
            .map_err(|_| "A batch or original action is active.")?;
        let _admission = crate::admission_lease::acquire(&root)
            .map_err(|_| "Another batch, recovery, or original action is active.")?;
        recovery_handoff::recover_durable(
            &root,
            &catalog,
            include_interrupted.unwrap_or(false),
            &excluded,
            &cancel,
        )
        .map_err(|error| {
            format!("Recovery could not be completed; the checkpoint was retained: {error}")
        })
    })
    .await
}
use serde_json::Value;

/// The token is created by explicit archive review; no renderer path is accepted.
#[tauri::command]
pub async fn recover_archived_queue(
    token: String,
    include_interrupted: Option<bool>,
    exclude_ids: Option<Vec<String>>,
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    adapter: State<'_, BatchAdapter>,
    grants: State<'_, Arc<crate::recovery_archive_selection::ArchiveGrants>>,
) -> Result<Value, String> {
    trusted(&window)?;
    if !recovery_policy_is_durable(service.directory()) {
        return Err("Archive recovery is unavailable until recovered-file safety restrictions are durable. The archive has been retained.".into());
    }
    if !uuid::Uuid::parse_str(&token).is_ok_and(|v| v.to_string() == token) {
        return Err("Invalid archive review token.".into());
    }
    let ids = exclude_ids.unwrap_or_default();
    if ids.len() > 10_000 || ids.iter().any(|id| uuid::Uuid::parse_str(id).is_err()) {
        return Err("Invalid existing file selection.".into());
    }
    let excluded = ids.into_iter().collect();
    let root = service.directory().to_owned();
    let grants = Arc::clone(&grants);
    let (coordinator, catalog, _) = adapter.move_dependencies();
    run(Duration::from_secs(120), move |cancel| {
        let _gate = coordinator
            .lock_for_original_action()
            .map_err(|_| "A batch or original action is active.")?;
        let _admission = crate::admission_lease::acquire(&root)
            .map_err(|_| "Another batch, recovery, or original action is active.")?;
        let archive = grants
            .open(&root, &token, &cancel)
            .map_err(|_| "Archive changed or review expired; review it again.")?;
        recovery_handoff::recover_archived_durable(
            &root,
            &catalog,
            include_interrupted.unwrap_or(false),
            &excluded,
            &cancel,
            &archive,
        )
        .map_err(|error| {
            format!("Archive recovery could not be completed; the archive was retained: {error}")
        })
    })
    .await
}

#[tauri::command]
pub async fn archive_queue(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    adapter: State<'_, BatchAdapter>,
) -> Result<String, String> {
    trusted(&window)?;
    let root = service.directory().to_owned();
    let (coordinator, _, _) = adapter.move_dependencies();
    run(Duration::from_secs(120), move |cancel| {
        let _gate = coordinator
            .lock_for_original_action()
            .map_err(|_| "A batch or original action is active.")?;
        let _admission = crate::admission_lease::acquire(&root)
            .map_err(|_| "Another batch, recovery, or original action is active.")?;
        if std::fs::metadata(root.join("batch-queue.json"))
            .map_err(|_| "Checkpoint could not be verified.")?
            .len()
            > 64 * 1024 * 1024
        {
            return Err("Checkpoint exceeds the archive size limit.".into());
        }
        let snapshot = SourceSnapshot::capture(&root.join("batch-queue.json"), &cancel)
            .map_err(|_| "Checkpoint could not be verified.")?;
        let expected = snapshot.identity.clone();
        drop(snapshot);
        match checkpoint_archive::archive(&root, &expected, &cancel)
            .map_err(|_| "Checkpoint could not be archived; review retained records.")?
        {
            ArchiveOutcome::Archived(path) => path
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| "Archived checkpoint path is invalid.".into()),
            ArchiveOutcome::NeedsReview(path) => Err(format!(
                "Checkpoint may have been archived at {}; review it before retrying.",
                path.display()
            )),
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    #[test]
    fn recovery_is_disabled_without_durable_recovered_identity_restrictions() {
        let root = std::env::temp_dir().join(format!("jxl-recovery-gate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        assert!(!super::recovery_policy_is_durable(&root));
        let fresh = root.join("fresh");
        assert!(crate::recovered_registry::prepare_new_profile(&fresh).unwrap());
        assert!(super::recovery_policy_is_durable(&fresh));
        std::fs::remove_file(fresh.join("recovered-provenance-v1")).unwrap();
        assert!(!super::recovery_policy_is_durable(&fresh));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn shared_gate_excludes_recovery_while_an_action_is_active() {
        let coordinator = crate::batch_coordinator::BatchCoordinator::default();
        let held = coordinator.lock_for_original_action().unwrap();
        assert!(coordinator.lock_for_original_action().is_err());
        drop(held);
        assert!(coordinator.lock_for_original_action().is_ok());
    }
    #[test]
    fn timeout_waits_for_an_already_committed_worker_result() {
        let outcome =
            tauri::async_runtime::block_on(super::run(std::time::Duration::from_millis(1), |_| {
                std::thread::sleep(std::time::Duration::from_millis(30));
                Ok::<_, String>("committed")
            }))
            .unwrap();
        assert_eq!(outcome, "committed");
    }
}
