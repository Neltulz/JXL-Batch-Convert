//! Typed retry IPC. IDs select session capabilities; paths and action intent come from Rust.
use crate::{
    batch_adapter::BatchAdapter, original_action_retry::RetryReview,
    thumbnail_commands::ThumbnailState,
};
use std::sync::{atomic::AtomicBool, mpsc};
use tauri::{AppHandle, Emitter, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

fn validate(window: &WebviewWindow) -> Result<(), String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if crate::batch_adapter::trusted_url(window.label(), &url) {
        Ok(())
    } else {
        Err("Untrusted window.".into())
    }
}
#[tauri::command]
pub fn list_retry_originals(
    window: WebviewWindow,
    adapter: State<'_, BatchAdapter>,
) -> Result<Vec<RetryReview>, String> {
    validate(&window)?;
    let (coordinator, _, _) = adapter.move_dependencies();
    coordinator
        .review_receipts()
        .retry_entries()
        .map_err(|error| error.to_string())
}
#[tauri::command]
pub async fn retry_original(
    id: String,
    window: WebviewWindow,
    app: AppHandle,
    adapter: State<'_, BatchAdapter>,
    thumbnails: State<'_, ThumbnailState>,
) -> Result<RetryReview, String> {
    validate(&window)?;
    if uuid::Uuid::parse_str(&id).is_err() {
        return Err("Invalid original action ID.".into());
    }
    let (coordinator, catalog, journal) = adapter.move_dependencies();
    let registry = coordinator.review_receipts();
    let expected = registry.get_retry(&id).map_err(|error| error.to_string())?;
    let root = journal
        .parent()
        .ok_or("Recovery history directory unavailable.")?
        .to_owned();
    let runtime = crate::original_move_coordinator::MoveRuntime::from_batch_adapter(
        &adapter,
        thumbnails.inner().clone(),
    );
    tauri::async_runtime::spawn_blocking(move || {
        let review = expected.review(&id);
        let warning = if expected.intent.action() == "delete" { "Permanently delete this original? This cannot be undone." } else if expected.intent.action() == "recycle" { "Retry recycling this original? Restore returns it to the app staging location." } else { "Retry moving this original to the same destination? Existing files will never be overwritten." };
        let message = format!("{warning}\n\nSource: {}\nVerified JXL: {}{}\n\nBoth files will be checked again. No conversion will run.", review.source_path.display(), review.output_path.display(), review.destination_path.as_ref().map(|v| format!("\nDestination: {}",v.display())).unwrap_or_default());
        if !app.dialog().message(message).title("Retry original action").kind(MessageDialogKind::Warning).buttons(MessageDialogButtons::OkCancel).blocking_show() { return Err("Original action cancelled; retry remains available.".into()); }
        let _admission = crate::admission_lease::acquire(&root).map_err(|_| "Another batch, recovery or original action is active.")?;
        // Lock ordering follows existing review commands. The runtime obtains the source-action gate.
        { let _idle = coordinator.lock_for_original_action().map_err(|e| e.to_string())?; }
        if !std::sync::Arc::ptr_eq(&expected, &registry.get_retry(&id).map_err(|e| e.to_string())?) { return Err("Retry expired; refresh original review.".into()); }
        crate::unresolved_output_gate::check(&root, &journal).map_err(|e| e.to_string())?;
        let (_lease, history, fresh) = crate::recovered_registry::acquire_batch_lease(&root).map_err(|_| "Recovered-file history unavailable; original retained.")?;
        let receipt = expected.receipt.commit();
        let identity = receipt.source_identity();
        if !fresh || history.contains_key(&(identity.device.clone(), identity.inode.clone())) { return Err("Recovered originals require review; original retained.".into()); }
        {
            let _idle = coordinator.lock_for_original_action().map_err(|e| e.to_string())?;
            expected.restore_catalog(&id, &catalog, &AtomicBool::new(false)).map_err(|e| format!("Original or published JXL changed or is unavailable: {e}. Review recovery records; no action was taken."))?;
        }
        let (send, receive) = mpsc::channel();
        let result = tauri::async_runtime::block_on(expected.execute(&id, &runtime, &AtomicBool::new(false), &send));
        drop(send);
        for notice in receive.try_iter() { let _ = window.emit("conversion-event", &notice); }
        let review = result.map_err(|e| format!("Original action could not complete: {e}. The saved action remains available; inspect recovery records if its location is uncertain."))?;
        registry.finish_retry(&id, &expected).map_err(|_| "Action completed; refresh original review and inspect recovery records.")?;
        Ok(review)
    }).await.map_err(|_| "Original retry worker failed.".to_owned())?
}
