//! Read-only shell reveal for verified session receipts only.
use serde::Deserialize;
use tauri::{State, WebviewWindow};
fn validate(window: &WebviewWindow) -> Result<(), String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if crate::batch_adapter::trusted_url(window.label(), &url) {
        Ok(())
    } else {
        Err("Untrusted window.".into())
    }
}
#[tauri::command]
pub async fn reveal_output(
    file_id: String,
    window: WebviewWindow,
    state: State<'_, crate::batch_adapter::BatchAdapter>,
) -> Result<(), String> {
    validate(&window)?;
    if uuid::Uuid::parse_str(&file_id).is_err() {
        return Err("Invalid file ID.".into());
    }
    let (coordinator, _, _) = state.move_dependencies();
    let registry = coordinator.review_receipts();
    tauri::async_runtime::spawn_blocking(move || {
        crate::output_reveal::reveal_with(
            &registry,
            &file_id,
            crate::output_reveal::show_in_explorer,
        )
        .map_err(|_| "No verified unchanged output is available for this file.".to_owned())
    })
    .await
    .map_err(|_| "Could not reveal output.".to_owned())?
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedRequest {
    archive_path: Option<String>,
    result_index: usize,
    expected_output_path: String,
}
#[tauri::command]
pub fn reveal_saved_output(request: SavedRequest, window: WebviewWindow) -> Result<(), String> {
    validate(&window)?;
    if request.result_index >= 10000
        || request.expected_output_path.is_empty()
        || request.expected_output_path.encode_utf16().count() > 32767
        || request
            .archive_path
            .as_ref()
            .is_some_and(|p| p.is_empty() || p.encode_utf16().count() > 32767)
    {
        return Err("Invalid saved output request.".into());
    }
    Err("Saved output reveal is unavailable until recovery records can be verified.".into())
}
