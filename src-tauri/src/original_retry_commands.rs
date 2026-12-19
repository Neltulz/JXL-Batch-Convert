//! ID-only IPC. Native confirmation precedes admission and a fresh verification.
use crate::{
    batch_adapter::BatchAdapter, original_action_retry::RetryReview, original_retry_store as store,
    thumbnail_commands::ThumbnailState,
};
use tauri::{AppHandle, Emitter, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveRetryResult {
    id: String,
    review: Option<RetryReview>,
    error: Option<String>,
}
type MoveSelection = (String, std::path::PathBuf, std::path::PathBuf, Option<std::path::PathBuf>);

fn select_moves(ids: &[String], inventory: &[RetryReview]) -> Result<Vec<MoveSelection>, String> {
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    if ids.is_empty() || ids.len() > 10_000 || unique.len() != ids.len()
        || ids.iter().any(|id| !uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == *id))
    { return Err("Invalid move retry selection.".into()); }
    let mut available = std::collections::HashMap::new();
    for review in inventory.iter().filter(|review| review.retry_action == Some("move")) {
        if available.insert(&review.id, review).is_some() {
            return Err("Duplicate saved move records require review.".into());
        }
    }
    ids.iter().map(|id| {
        let review = available.get(id).ok_or("A selected move is no longer available. Refresh the log and try again.")?;
        Ok((id.clone(), review.source_path.clone(), review.output_path.clone(), review.destination_path.clone()))
    }).collect()
}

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

/// Retries only explicitly selected move records; each record is reauthorized
/// and checked again immediately before execution.
#[tauri::command]
pub async fn retry_original_moves(
    ids: Vec<String>,
    window: WebviewWindow,
    app: AppHandle,
    adapter: State<'_, BatchAdapter>,
    thumbnails: State<'_, ThumbnailState>,
) -> Result<Vec<MoveRetryResult>, String> {
    validate(&window)?;
    if ids.is_empty() || ids.len() > 10_000 { return Err("Invalid move retry selection.".into()); }
    let (coordinator, catalog, journal) = adapter.move_dependencies();
    let decoder = adapter.retry_decoder();
    let runtime = crate::original_move_coordinator::MoveRuntime::from_batch_adapter(
        &adapter, thumbnails.inner().clone(),
    );
    tauri::async_runtime::spawn_blocking(move || {
        let inventory = store::list(&journal, &decoder, &coordinator.review_receipts())
            .map_err(|_| "Could not load original move retries.".to_owned())?;
        let selected = select_moves(&ids, &inventory)?;
        let preview = selected.iter().take(10).map(|(_, source, _, dest)| format!(
            "\n{} → {}", source.display(), dest.as_ref().map(|v| v.display().to_string()).unwrap_or_default()
        )).collect::<String>();
        let more = if selected.len() > 10 { format!("\n... and {} more.", selected.len() - 10) } else { String::new() };
        let message = format!("Retry {} original moves? Existing files will not be overwritten. Each source and JXL will be checked again; no conversion will run.{}{}", selected.len(), preview, more);
        if !app.dialog().message(message).title("Retry original moves")
            .kind(MessageDialogKind::Warning).buttons(MessageDialogButtons::OkCancel).blocking_show() {
            return Err("Original moves cancelled. Retries remain available.".into());
        }
        let service = crate::original_retry_service::RetryService {
            coordinator: &coordinator, catalog: &catalog, runtime: &runtime, journal: &journal, decoder: &decoder,
        };
        Ok(selected.into_iter().map(|(id, source, output, destination)| {
            let result = service.run(&id, |review| review.retry_action == Some("move")
                && review.source_path == source && review.output_path == output
                && review.destination_path == destination,
                |notice| { let _ = window.emit("conversion-event", &notice); });
            match result {
                Ok(review) => MoveRetryResult { id, review: Some(review), error: None },
                Err(error) => MoveRetryResult { id, review: None, error: Some(error) },
            }
        }).collect())
    }).await.map_err(|_| "Original move retry worker failed.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(id: &str, action: Option<&'static str>) -> RetryReview {
        let mut value = RetryReview::unavailable(id);
        value.retry_action = action;
        value.source_path = "source.png".into();
        value.output_path = "output.jxl".into();
        value.destination_path = Some("originals/source.png".into());
        value
    }
    #[test]
    fn bulk_selection_requires_unique_available_move_ids() {
        let a = uuid::Uuid::new_v4().to_string();
        let b = uuid::Uuid::new_v4().to_string();
        let inventory = vec![item(&a, Some("move")), item(&b, Some("delete"))];
        assert_eq!(select_moves(&[a.clone()], &inventory).unwrap().len(), 1);
        assert!(select_moves(&[a.clone(), a.clone()], &inventory).is_err());
        assert!(select_moves(&[a, b], &inventory).is_err());
        assert!(select_moves(&["not-an-id".into()], &inventory).is_err());
        assert!(select_moves(&[], &inventory).is_err());
    }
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
