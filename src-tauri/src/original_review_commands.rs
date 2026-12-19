//! Experimental move review: session receipts plus native destination and confirmation.
//! No recovered journal record or renderer-supplied path/boolean grants authority.
use crate::{
    batch_adapter::BatchAdapter,
    original_eligibility::{self, Policy, ReviewApproval},
    original_move::Action,
    original_move_coordinator::MoveRuntime,
    thumbnail_commands::ThumbnailState,
};
use std::{
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, mpsc},
};
use tauri::{AppHandle, Emitter, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

fn trusted_window(window: &WebviewWindow) -> Result<(), String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    let trusted = url.username().is_empty()
        && url.password().is_none()
        && match (url.scheme(), url.host_str(), url.port()) {
            ("tauri", Some("localhost"), None)
            | ("http" | "https", Some("tauri.localhost"), None) => true,
            ("http", Some("127.0.0.1"), Some(1420)) if cfg!(debug_assertions) => true,
            _ => false,
        };
    if window.label() != "main" || !trusted {
        return Err("Untrusted window.".into());
    }
    Ok(())
}
fn destination(directory: &Path, source: &Path) -> Result<PathBuf, String> {
    if !directory.is_absolute()
        || directory.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
    {
        return Err("Invalid destination folder.".into());
    }
    let name = source.file_name().ok_or("Invalid source filename.")?;
    let path = directory.join(name);
    if path == source {
        return Err("Choose a different folder.".into());
    }
    Ok(path)
}

/// Only `move` is implemented. The native folder picker and native confirmation
/// are deliberate per-file decisions; retries always require a new confirmation.
#[tauri::command]
pub async fn review_original(
    id: String,
    action: String,
    window: WebviewWindow,
    app: AppHandle,
    adapter: State<'_, BatchAdapter>,
    thumbnails: State<'_, ThumbnailState>,
) -> Result<serde_json::Value, String> {
    trusted_window(&window)?;
    if uuid::Uuid::parse_str(&id).is_err() || action != "move" {
        return Err("Unsupported review request.".into());
    }
    let (coordinator, catalog, journal) = adapter.move_dependencies();
    let registry_root = journal
        .parent()
        .ok_or("Recovery history directory is unavailable.")?
        .to_owned();
    let registry = coordinator.review_receipts();
    let reviewed = registry
        .get(&id)
        .map_err(|_| "No verified conversion is available for review.")?;
    let catalog_path = catalog
        .resolve_id(&id)
        .map_err(|_| "Source is no longer available.")?;
    if catalog_path != reviewed.receipt.source_path() {
        return Err("Source changed; review again.".into());
    }
    let runtime = MoveRuntime::from_batch_adapter(&adapter, thumbnails.inner().clone());
    tauri::async_runtime::spawn_blocking(move || {
        let folder = app.dialog().file().set_title("Choose folder for the original").blocking_pick_folder().ok_or("Move cancelled.")?.into_path().map_err(|_| "Invalid destination folder.")?;
        let target = destination(&folder, reviewed.receipt.source_path())?;
        let message = format!("Move this original?\n\nFrom: {}\nTo: {}\nVerified output: {}", reviewed.receipt.source_path().display(), target.display(), reviewed.receipt.destination.display());
        let confirmed = app.dialog().message(message).title("Confirm original move").kind(MessageDialogKind::Warning).buttons(MessageDialogButtons::OkCancel).blocking_show();
        if !confirmed { return Err("Move cancelled.".to_string()); }
        let _admission = crate::admission_lease::acquire(&registry_root).map_err(|_| "Another batch, recovery, or original action is active; the original was retained.")?;
        crate::unresolved_output_gate::check(&registry_root, &journal).map_err(|error| error.to_string())?;
        let (_lease, history, fresh) = crate::recovered_registry::acquire_batch_lease(&registry_root).map_err(|_| "Recovered-file history is unavailable; the original was retained.")?;
        let source_identity = reviewed.receipt.source_identity();
        if !fresh || history.contains_key(&(source_identity.device.clone(), source_identity.inode.clone())) {
            return Err("Recovered or unverified original history requires review; the original was retained.".into());
        }
        let approval = ReviewApproval::acknowledge_move(&reviewed.receipt, &target, true).map_err(|_| "Move approval is invalid.")?;
        let cancel = AtomicBool::new(false);
        let eligibility = original_eligibility::assess(Some(&reviewed.receipt), Policy { action: Action::Move, keep_if_not_smaller: reviewed.keep_if_not_smaller }, Some(approval), &cancel).map_err(|_| "Source or verified output changed; review again.")?.ok_or("Original is retained because the output is not smaller.")?;
        let reviewed = registry.consume(&id, &reviewed).map_err(|_| "Review expired; review again.")?;
        let (send, recv) = mpsc::channel();
        let intent = crate::original_action_retry::RetryIntent::Move {
            destination: target.clone(),
            prepare_subfolder: false,
        };
        let result = crate::original_retry_store::plan(
            &id, &reviewed.receipt, None, &intent, reviewed.keep_if_not_smaller,
        ).and_then(|_| tauri::async_runtime::block_on(runtime.move_original(
            &id, &reviewed.receipt, eligibility, &target, &cancel, &send,
        )));
        if result.is_ok() {
            let _ = crate::original_retry_store::close_plan(&reviewed.receipt);
        }
        drop(send);
        let mut delivered = true;
        for notice in recv.try_iter() { delivered &= window.emit("conversion-event", &notice).is_ok(); }
        let result = match result {
            Ok(value) => value,
            Err(_) => {
                if reviewed.receipt.mutation_possible.load(std::sync::atomic::Ordering::Acquire) {
                    return Err("Move may have completed. Inspect recovery records before taking further action.".into());
                }
                let keep = reviewed.keep_if_not_smaller;
                registry.insert_retry(id.clone(), crate::original_action_retry::RetryReceipt::Reviewed(reviewed), intent, keep).map_err(|_| "Move failed; retry state unavailable. Review recovery records.")?;
                return Err("Move could not be completed. Retry the same move from Original file review; the source and published JXL will be checked again.".into());
            }
        };
        Ok(serde_json::json!({"id":id,"fileId":id,"sourcePath":reviewed.receipt.source_path(),"outputPath":reviewed.receipt.destination,"destinationPath":target,"status":"moved","reasons":[],"message": if result.notification_delivered && delivered { "Original moved after explicit review." } else { "Original moved; refresh the queue." }}))
    }).await.map_err(|_| "Review worker failed.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn destination_is_bound_to_selected_folder_and_original_name() {
        let root = std::env::temp_dir().join("jxl-review-test");
        let source = root.join("input.png");
        assert_eq!(
            destination(&root.join("chosen"), &source).unwrap(),
            root.join("chosen/input.png")
        );
        assert!(destination(&root, &source).is_err());
        assert!(destination(Path::new("relative"), &source).is_err());
        assert!(destination(&root.join(".."), &source).is_err());
    }
}
