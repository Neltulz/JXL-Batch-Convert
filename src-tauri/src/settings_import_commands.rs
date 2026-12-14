//! Explicit settings import via native picker; no renderer-supplied path.
use crate::{settings::Settings, settings_commands::SettingsService};
use std::sync::Arc;
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
pub async fn import_settings(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
) -> Result<Option<Settings>, String> {
    if !crate::batch_adapter::trusted_url(
        window.label(),
        &window.url().map_err(|_| "Untrusted window.")?,
    ) {
        return Err("Untrusted window.".into());
    }
    let selected = tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("Settings", &["json"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| "Unable to open settings picker.")?;
    let Some(selected) = selected else {
        return Ok(None);
    };
    let path = selected.into_path().map_err(|_| "Invalid settings file.")?;
    let service = Arc::clone(&service);
    tauri::async_runtime::spawn_blocking(move || {
        let candidate = crate::settings_migration::import_electron_settings(&path)
            .map_err(|_| "Unable to read or validate settings file.")?;
        let value = serde_json::to_value(candidate).map_err(|_| "Invalid settings file.")?;
        service.save(value).map(Some)
    })
    .await
    .map_err(|_| "Settings import failed.")?
}
