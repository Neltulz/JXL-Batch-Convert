//! Native saved-queue dialogs. A selected manifest grants read-only inspection,
//! never original mutation or automatic conversion.
use crate::{
    drop_intake::{self, DropState},
    file_picker::{PickerGuard, PickerState},
    saved_queue_export, saved_queue_import, saved_queue_storage,
};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::Duration,
};
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
static WORKER: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();

fn worker_permit() -> Result<tokio::sync::OwnedSemaphorePermit, String> {
    WORKER
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(1)))
        .clone()
        .try_acquire_owned()
        .map_err(|_| "Another queue operation is still finishing.".into())
}

#[tauri::command]
pub async fn save_queue(
    request: Value,
    window: WebviewWindow,
    picker: State<'_, PickerState>,
    catalog: State<'_, DropState>,
) -> Result<bool, String> {
    if window.label() != "main" {
        return Err("Untrusted window.".into());
    }
    let _guard = PickerGuard::acquire(&picker)?;
    let export = saved_queue_export::resolve(request, &catalog).map_err(str::to_owned)?;
    let selected = tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("JXL queue", &["json"])
            .blocking_save_file()
    })
    .await
    .map_err(|_| "Could not open the queue save dialog.".to_owned())?;
    let Some(selected) = selected else {
        return Ok(false);
    };
    let path = selected
        .into_path()
        .map_err(|_| "Selected queue is not a local file.".to_owned())?;
    let permit = worker_permit()?;
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let task = tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        let bytes = saved_queue_export::build(export, &worker_cancel).map_err(str::to_owned)?;
        if worker_cancel.load(Ordering::Acquire) {
            return Err("Queue saving was cancelled.".to_owned());
        }
        saved_queue_storage::write_new(&path, &bytes).map_err(|_| "Could not save queue. Existing files are never replaced; review any newly created partial file.".to_owned())?;
        Ok(true)
    });
    match tokio::time::timeout(Duration::from_secs(120), task).await {
        Ok(result) => result.map_err(|_| "Queue save worker failed.".to_owned())?,
        Err(_) => {
            cancel.store(true, Ordering::Release);
            Err("Queue saving timed out; please retry with fewer files.".into())
        }
    }
}

#[tauri::command]
pub async fn load_queue(
    window: WebviewWindow,
    picker: State<'_, PickerState>,
    catalog: State<'_, DropState>,
) -> Result<Option<Value>, String> {
    if window.label() != "main" {
        return Err("Untrusted window.".into());
    }
    let _guard = PickerGuard::acquire(&picker)?;
    let selected = tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("JXL queue", &["json"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| "Could not open the queue selection dialog.".to_owned())?;
    let Some(selected) = selected else {
        return Ok(None);
    };
    let path = selected
        .into_path()
        .map_err(|_| "Selected queue is not a local file.".to_owned())?;
    let permit = worker_permit()?;
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let task = tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        let bytes = saved_queue_storage::read(&path)
            .map_err(|_| "Could not read or validate the selected queue.".to_owned())?;
        saved_queue_import::assess(&bytes, &worker_cancel).map_err(str::to_owned)
    });
    let assessed = match tokio::time::timeout(Duration::from_secs(120), task).await {
        Ok(result) => result.map_err(|_| "Queue load worker failed.".to_owned())??,
        Err(_) => {
            cancel.store(true, Ordering::Release);
            return Err("Queue loading timed out; please retry with fewer files.".into());
        }
    };
    Ok(Some(finish_load(assessed, &catalog)?))
}

fn finish_load(
    assessed: saved_queue_import::Assessed,
    catalog: &DropState,
) -> Result<Value, String> {
    if assessed.discovery.files.len() != assessed.accepted.len()
        || assessed
            .discovery
            .files
            .iter()
            .zip(&assessed.accepted)
            .any(|(file, accepted)| file.path != accepted.path)
    {
        return Err("Could not safely match loaded files.".into());
    }
    let mut intake = serde_json::to_value(drop_intake::build_result(assessed.discovery, catalog)?)
        .map_err(|_| "Could not prepare loaded queue.".to_owned())?;
    let files = intake
        .get_mut("files")
        .and_then(Value::as_array_mut)
        .ok_or("Could not prepare loaded queue.")?;
    if files.len() != assessed.accepted.len() {
        return Err("Could not safely match loaded files.".into());
    }
    for (file, accepted) in files.iter_mut().zip(assessed.accepted) {
        let object = file
            .as_object_mut()
            .ok_or("Could not prepare loaded queue.")?;
        for (key, value) in accepted
            .choices
            .as_object()
            .ok_or("Invalid saved file choices.")?
        {
            object.insert(key.clone(), value.clone());
        }
    }
    Ok(serde_json::json!({"intake":intake,"settings":assessed.settings}))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[cfg(feature = "experimental-batch")]
    #[test]
    fn saved_queue_restart_requires_recovery_to_remain_disabled() {
        let root =
            std::env::temp_dir().join(format!("jxl-recovered-queue-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("source.png");
        std::fs::write(&path, b"owned source").unwrap();
        let cancel = AtomicBool::new(false);
        let identity = crate::source_identity::SourceSnapshot::capture(&path, &cancel)
            .unwrap()
            .identity;
        let original = DropState::default();
        let id = uuid::Uuid::new_v4().to_string();
        original
            .register_recovered(
                &id,
                &path,
                std::path::Path::new(""),
                &serde_json::to_value(identity).unwrap(),
            )
            .unwrap();
        let request = serde_json::json!({"fileIds":[id], "settings":crate::settings::Settings::defaults("encoder",4)});
        let bytes = saved_queue_export::build(
            saved_queue_export::resolve(request, &original).unwrap(),
            &cancel,
        )
        .unwrap();
        let restarted = DropState::default();
        let loaded = finish_load(
            saved_queue_import::assess(&bytes, &cancel).unwrap(),
            &restarted,
        )
        .unwrap();
        let restored_id = loaded["intake"]["files"][0]["id"].as_str().unwrap();
        // The saved queue is not a durable recovery-provenance store. Keep
        // handoff disabled until a restart-safe admission check exists.
        assert!(restarted.resolve_bound(restored_id).unwrap().1.is_none());
        assert!(!crate::recovery_commands::recovery_policy_is_durable(&root));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    fn iff_alpha_roundtrip_requires_unchanged_reviewed_identity() {
        let root = std::env::temp_dir().join(format!("jxl-alpha-queue-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("image.iff");
        std::fs::write(&path, b"owned source").unwrap();
        let state = DropState::default();
        let intake =
            drop_intake::build_result(crate::catalog::discover(&[root.clone()], &[]), &state)
                .unwrap();
        let intake = serde_json::to_value(intake).unwrap();
        let id = intake["files"][0]["id"].as_str().unwrap();
        let identity =
            crate::source_identity::SourceSnapshot::capture(&path, &AtomicBool::new(false))
                .unwrap()
                .identity;
        let mut request = serde_json::json!({"fileIds":[id], "settings":crate::settings::Settings::defaults("encoder",4), "colorInterpretations":{id:"srgb"}, "iffAlphaAssociations":{id:"straight"}, "reviewedSourceIdentities":{id:identity}});
        let bytes = saved_queue_export::build(
            saved_queue_export::resolve(request.clone(), &state).unwrap(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let loaded = finish_load(
            saved_queue_import::assess(&bytes, &AtomicBool::new(false)).unwrap(),
            &DropState::default(),
        )
        .unwrap();
        assert_eq!(loaded["intake"]["files"][0]["iffAlpha"], "straight");
        assert_eq!(
            loaded["intake"]["files"][0]["reviewedSourceIdentity"],
            request["reviewedSourceIdentities"][id]
        );
        request["reviewedSourceIdentities"][id]["sha256"] = "a".repeat(64).into();
        assert!(saved_queue_export::build(
            saved_queue_export::resolve(request.clone(), &state).unwrap(),
            &AtomicBool::new(false)
        )
        .is_err());
        request
            .as_object_mut()
            .unwrap()
            .remove("reviewedSourceIdentities");
        assert!(saved_queue_export::build(
            saved_queue_export::resolve(request, &state).unwrap(),
            &AtomicBool::new(false)
        )
        .is_err());
        std::fs::write(&path, b"changed source").unwrap();
        let changed = saved_queue_import::assess(&bytes, &AtomicBool::new(false)).unwrap();
        assert!(changed.accepted.is_empty());
        assert_eq!(changed.discovery.errors.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn queue_roundtrip_preserves_choices_and_rejects_changed_files() {
        let root =
            std::env::temp_dir().join(format!("jxl-queue-roundtrip-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("nested")).unwrap();
        let path = root.join("nested").join("image.exr");
        std::fs::write(&path, b"source").unwrap();
        let original = DropState::default();
        let intake =
            drop_intake::build_result(crate::catalog::discover(&[root.clone()], &[]), &original)
                .unwrap();
        let intake = serde_json::to_value(intake).unwrap();
        let id = intake["files"][0]["id"].as_str().unwrap();
        let request = serde_json::json!({"fileIds":[id], "settings":crate::settings::Settings::defaults("encoder",4), "colorInterpretations":{id:"linear-srgb"},"encodingOverrides":{id:{"effort":6}},"exrSelections":{id:{"layer":"beauty"}}});
        let bytes = saved_queue_export::build(
            saved_queue_export::resolve(request, &original).unwrap(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(saved_queue_import::assess(&bytes, &AtomicBool::new(true)).is_err());
        let queue_path = root.join("queue.json");
        saved_queue_storage::write_new(&queue_path, &bytes).unwrap();
        let loaded = saved_queue_storage::read(&queue_path).unwrap();
        let restored = DropState::default();
        let result = finish_load(
            saved_queue_import::assess(&loaded, &AtomicBool::new(false)).unwrap(),
            &restored,
        )
        .unwrap();
        assert_eq!(result["intake"]["files"][0]["relativeDirectory"], "nested");
        assert_eq!(
            result["intake"]["files"][0]["colorInterpretation"],
            "linear-srgb"
        );
        assert_eq!(
            result["intake"]["files"][0]["encodingOverrides"]["effort"],
            6
        );
        assert_eq!(
            result["intake"]["files"][0]["exrSelection"]["layer"],
            "beauty"
        );
        std::fs::write(&path, b"modified").unwrap();
        let result = finish_load(
            saved_queue_import::assess(&loaded, &AtomicBool::new(false)).unwrap(),
            &DropState::default(),
        )
        .unwrap();
        assert_eq!(result["intake"]["files"].as_array().unwrap().len(), 0);
        assert_eq!(result["intake"]["errors"].as_array().unwrap().len(), 1);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(queue_path).unwrap();
        std::fs::remove_dir(root.join("nested")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
