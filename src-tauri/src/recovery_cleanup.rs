//! One-shot, reviewed recovery cleanup. No renderer path or journal content
//! ever enters the deletion set. Only commit may request DELETE access.
mod details;
mod inventory;
use crate::{
    batch_adapter::BatchAdapter, batch_coordinator::BatchCoordinator, recovery_commands,
    settings_commands::SettingsService,
};
use inventory::{scan, Snapshot};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{State, WebviewWindow};

#[derive(Serialize)]
pub(crate) struct Preview {
    token: String,
    items: Vec<Item>,
    retained: Vec<PathBuf>,
}

#[derive(Serialize)]
struct Item {
    path: PathBuf,
    category: &'static str,
    bytes: u64,
    directory: bool,
    entries: Vec<Entry>,
    warning: Option<&'static str>,
}

#[derive(Serialize)]
struct Entry {
    path: String,
    state: Reference,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Reference {
    Queue(crate::checkpoint::QueueState),
    Journal(&'static str),
}

#[derive(Serialize, Default)]
pub(crate) struct Outcome {
    deleted: usize,
    failures: Vec<Failure>,
}

#[derive(Serialize)]
struct Failure {
    path: PathBuf,
    error: String,
}

struct Plan {
    token: String,
    created: Instant,
    snapshot: Snapshot,
}

#[derive(Default)]
pub(crate) struct Reviews(Mutex<Option<Plan>>);

const EXPIRED: &str = "Recovery history changed or the review expired. Review it again.";

impl Reviews {
    fn preview(&self, root: &Path, cancel: &AtomicBool) -> Result<Preview, String> {
        let mut current = self.0.lock().map_err(|_| EXPIRED)?;
        *current = None;
        let reviewed = scan(root, false, cancel)
            .map_err(|e| format!("Could not safely review recovery history. {e}"))?;
        let token = uuid::Uuid::new_v4().to_string();
        *current = Some(Plan {
            token: token.clone(),
            created: Instant::now(),
            snapshot: reviewed.snapshot,
        });
        Ok(Preview {
            token,
            items: reviewed.items,
            retained: reviewed.retained,
        })
    }

    fn commit(
        &self,
        root: &Path,
        token: &str,
        coordinator: &BatchCoordinator,
        cancel: &AtomicBool,
    ) -> Result<Outcome, String> {
        let plan = self.0.lock().map_err(|_| EXPIRED)?.take().ok_or(EXPIRED)?;
        if token != plan.token || plan.created.elapsed() > Duration::from_secs(15 * 60) {
            return Err(EXPIRED.into());
        }
        // Re-open and verify every reviewed object before the first mutation.
        let pinned = scan(root, true, cancel)
            .map_err(|e| format!("Nothing was deleted. Review recovery history again. {e}"))?;
        if pinned.snapshot != plan.snapshot || cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(EXPIRED.into());
        }
        // Session-only permissions may remain even when no journal was written.
        coordinator
            .review_receipts()
            .clear()
            .map_err(|_| "Could not invalidate original action receipts.")?;
        Ok(pinned.dispose())
    }
}

async fn guarded<T: Send + 'static>(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    adapter: State<'_, BatchAdapter>,
    operation: impl FnOnce(&Path, &BatchCoordinator, &AtomicBool) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    recovery_commands::trusted(&window)?;
    let root = service.directory().to_owned();
    let (coordinator, _, _) = adapter.move_dependencies();
    recovery_commands::run(Duration::from_secs(120), move |cancel| {
        let _gate = coordinator.lock_for_original_action()
            .map_err(|_| "A batch or original action is active.")?;
        if !coordinator.background.is_idle() {
            return Err("Wait for background moves to finish or cancel them before clearing recovery history.".into());
        }
        let _lease = crate::admission_lease::acquire_for_status(&root)
            .map_err(|_| "Batch admission is unavailable. Wait for other work to finish and try again.")?;
        operation(&root, &coordinator, &cancel)
    }).await
}

#[tauri::command]
pub(crate) async fn preview_recovery_cleanup(
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    adapter: State<'_, BatchAdapter>,
    reviews: State<'_, Arc<Reviews>>,
) -> Result<Preview, String> {
    let reviews = Arc::clone(&reviews);
    guarded(window, service, adapter, move |root, _, cancel| {
        reviews.preview(root, cancel)
    })
    .await
}

#[tauri::command]
pub(crate) async fn commit_recovery_cleanup(
    token: String,
    window: WebviewWindow,
    service: State<'_, Arc<SettingsService>>,
    adapter: State<'_, BatchAdapter>,
    reviews: State<'_, Arc<Reviews>>,
) -> Result<Outcome, String> {
    let reviews = Arc::clone(&reviews);
    guarded(
        window,
        service,
        adapter,
        move |root, coordinator, cancel| reviews.commit(root, &token, coordinator, cancel),
    )
    .await
}

#[cfg(test)]
mod tests;
