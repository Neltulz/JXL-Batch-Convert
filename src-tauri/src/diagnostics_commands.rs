//! Narrow diagnostics command; writes only after full validation/formatting.
use std::sync::Arc;
use tauri::{AppHandle, State, WebviewWindow};
#[tauri::command]
pub async fn copy_diagnostics(
    request: crate::diagnostics::Request,
    window: WebviewWindow,
    app: AppHandle,
    service: State<'_, Arc<crate::settings_commands::SettingsService>>,
) -> Result<(), String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if !crate::batch_adapter::trusted_url(window.label(), &url) {
        return Err("Untrusted window.".into());
    }
    #[cfg(windows)]
    let owner = window.hwnd().map_err(|_| "Clipboard owner unavailable.")?.0 as usize;
    #[cfg(not(windows))]
    let owner = 0usize;
    let service = service.inner().clone();
    let version = app.package_info().version.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let settings = serde_json::to_value(
            service
                .load()
                .map_err(|_| "Unable to read settings for diagnostics.")?,
        )
        .map_err(|_| "Unable to prepare diagnostics.")?;
        let checkpoint = crate::diagnostics::inspect_checkpoint(service.directory());
        let report = crate::diagnostics::format(request, &version, &settings, &checkpoint)
            .map_err(str::to_owned)?;
        crate::diagnostics_clipboard::write_with(&report, |text| {
            crate::diagnostics_clipboard::write_windows(text, owner)
        })
        .map_err(|_| "Could not copy diagnostics to clipboard.".to_owned())
    })
    .await
    .map_err(|_| "Diagnostics worker failed.".to_owned())?
}
