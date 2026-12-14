//! Native user-selected, create-only results export.
use crate::{
    file_picker::{PickerGuard, PickerState},
    results_export,
};
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
pub async fn export_results(
    entries: serde_json::Value,
    window: WebviewWindow,
    picker: State<'_, PickerState>,
) -> Result<bool, String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if !crate::batch_adapter::trusted_url(window.label(), &url) {
        return Err("Untrusted window.".into());
    }
    let bytes = results_export::encode(entries).map_err(str::to_owned)?;
    let _guard = PickerGuard::acquire(&picker)?;
    let selected = tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("JSON", &["json"])
            .blocking_save_file()
    })
    .await
    .map_err(|_| "Could not open export dialog.")?;
    let Some(selected) = selected else {
        return Ok(false);
    };
    let path = selected
        .into_path()
        .map_err(|_| "Selected export is not a local file.")?;
    tauri::async_runtime::spawn_blocking(move || results_export::write_new(&path,&bytes).map(|_|true).map_err(|_|"Could not export results. Existing files are never replaced; review any newly created partial file.".to_owned())).await.map_err(|_|"Results export worker failed.".to_owned())?
}
