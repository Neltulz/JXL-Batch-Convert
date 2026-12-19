//! ID-only IPC. Native confirmation precedes admission and a fresh verification.
use crate::{
    batch_adapter::BatchAdapter, original_action_retry::RetryReview, original_retry_store as store,
    thumbnail_commands::ThumbnailState,
};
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
pub async fn list_retry_originals(
    window: WebviewWindow,
    adapter: State<'_, BatchAdapter>,
) -> Result<Vec<RetryReview>, String> {
    validate(&window)?;
    let (coordinator, _, journal) = adapter.move_dependencies();
    let decoder = adapter.retry_decoder();
    tauri::async_runtime::spawn_blocking(move || {
        store::list(&journal, &decoder, &coordinator.review_receipts()).map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Original retry inventory failed.".to_owned())?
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
    if !uuid::Uuid::parse_str(&id).is_ok_and(|u| u.to_string() == id) {
        return Err("Invalid original action ID.".into());
    }
    let (coordinator, catalog, journal) = adapter.move_dependencies();
    let decoder = adapter.retry_decoder();
    let runtime = crate::original_move_coordinator::MoveRuntime::from_batch_adapter(
        &adapter,
        thumbnails.inner().clone(),
    );
    tauri::async_runtime::spawn_blocking(move || {
        let service = crate::original_retry_service::RetryService {
            coordinator: &coordinator,
            catalog: &catalog,
            runtime: &runtime,
            journal: &journal,
            decoder: &decoder,
        };
        service.run(
            &id,
            |review| confirm(&app, review),
            |notice| {
                let _ = window.emit("conversion-event", &notice);
            },
        )
    })
    .await
    .map_err(|_| "Original retry worker failed.".to_owned())?
}

fn confirm(app: &AppHandle, review: &RetryReview) -> bool {
    let warning = match review.retry_action {
        Some("delete") => "Permanently delete this original? This cannot be undone.",
        Some("recycle") => "Retry recycling this original? Restore returns it to the app staging location.",
        Some("move") => "Retry moving this original to the same destination? Existing files will never be overwritten.",
        _ => return false,
    };
    let destination = review
        .destination_path
        .as_ref()
        .map(|v| format!("\nDestination: {}", v.display()))
        .unwrap_or_default();
    let message = format!(
        "{warning}\n\nSource: {}\nVerified JXL: {}{destination}\n\nBoth files will be checked again. No conversion will run.",
        review.source_path.display(), review.output_path.display(),
    );
    app.dialog()
        .message(message)
        .title("Retry original action")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancel)
        .blocking_show()
}
