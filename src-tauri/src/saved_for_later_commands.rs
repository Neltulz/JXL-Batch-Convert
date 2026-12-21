//! The webview selects opaque IDs only. The backend owns every source path.
use crate::{
    batch_adapter::{self, BatchAdapter},
    drop_intake::DropState,
    saved_for_later::{self as queue, Restored, Saved, Summary},
    settings_commands::SettingsService,
};
use std::{path::Path, sync::Arc};
use tauri::{State, WebviewWindow};

async fn run<T: Send + 'static>(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    work: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    batch_adapter::validate_window(&window)?;
    let root = service.directory().to_owned();
    tauri::async_runtime::spawn_blocking(move || work(&root))
        .await
        .map_err(|_| "Saved queue service unavailable.".to_owned())?
}

#[tauri::command]
pub async fn list_saved_for_later(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
) -> Result<Vec<Summary>, String> {
    run(window, service, queue::list).await
}

#[tauri::command]
pub async fn forget_saved_for_later(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    ids: Vec<String>,
) -> Result<Vec<Summary>, String> {
    run(window, service, move |root| queue::forget(root, ids)).await
}

#[tauri::command]
pub async fn save_for_later(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    batch: State<'_, BatchAdapter>,
    catalog: State<'_, DropState>,
    ids: Vec<String>,
) -> Result<Saved, String> {
    batch_adapter::validate_window(&window)?;
    queue::check_ids(&ids, false)?;
    let sources = batch.converted_sources(&ids)?;
    let catalog = catalog.catalog_view();
    run(window, service, move |root| {
        // Finished is emitted just before the batch worker releases this lease.
        let _lease = crate::admission_lease::acquire_for_batch(root)
            .map_err(|_| "Could not save while another batch or original action is active.")?;
        queue::save(root, &catalog, ids, sources)
    })
    .await
}

#[tauri::command]
pub async fn restore_saved_for_later(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    catalog: State<'_, DropState>,
    ids: Vec<String>,
    active_ids: Vec<String>,
) -> Result<Restored, String> {
    let catalog = catalog.catalog_view();
    run(window, service, move |root| {
        let _lease = crate::admission_lease::acquire_for_batch(root)
            .map_err(|_| "Wait for the current batch or original action to finish.")?;
        queue::restore(root, &catalog, ids, active_ids)
    })
    .await
}

#[tauri::command]
pub async fn save_queued_for_later(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    catalog: State<'_, DropState>,
    request: queue::manual::Request,
) -> Result<Saved, String> {
    let catalog = catalog.catalog_view();
    run(window, service, move |root| {
        let _lease = crate::admission_lease::acquire_for_batch(root)
            .map_err(|_| "Wait for the current batch or original action to finish.")?;
        queue::manual::save_selected(root, &catalog, request)
    })
    .await
}
