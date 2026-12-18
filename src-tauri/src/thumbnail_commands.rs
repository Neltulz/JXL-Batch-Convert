//! Narrow, read-only thumbnail command. This is only an initial SDR raster
//! implementation; EXR/IFF/JXR, HDR, ICC-aware rendering, caching, invalidation,
//! cache invalidation and coordinated source action integration remain unimplemented.
//! Keep the application migration gate enabled until those are complete.

use crate::{
    drop_intake::DropState,
    thumbnail::{self, RasterFormat},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
#[cfg(not(debug_assertions))]
use tauri::Manager;
use tauri::{AppHandle, State, WebviewWindow};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};

const PREVIEW_DIMENSION: u32 = 192;
const PREVIEW_BYTES: usize = 256 * 1024;
// Each decoder runs with one thread and its own pixel cache. Bound aggregate
// memory use even on hosts with many logical processors.
const MAX_CONCURRENT_PREVIEWS: usize = 4;
const MAX_PENDING_PREVIEWS: usize = 4096;
const QUIESCE_TIMEOUT: Duration = Duration::from_secs(10);

struct Cancellation {
    requested: AtomicBool,
    notify: Notify,
}
impl Cancellation {
    fn cancel(&self) {
        self.requested.store(true, Ordering::Release);
        self.notify.notify_one();
    }
}

struct Request {
    file_id: String,
    cancel: Arc<Cancellation>,
}

#[derive(Default)]
struct StateData {
    blocked: HashSet<String>,
    requests: HashMap<uuid::Uuid, Request>,
}

struct StateInner {
    data: Mutex<StateData>,
    workers: Arc<Semaphore>,
    changed: Notify,
}

#[derive(Clone)]
pub struct ThumbnailState(Arc<StateInner>);
impl Default for ThumbnailState {
    fn default() -> Self {
        let workers = std::thread::available_parallelism()
            .map_or(2, usize::from)
            .clamp(2, MAX_CONCURRENT_PREVIEWS);
        Self::with_workers(workers)
    }
}

impl ThumbnailState {
    fn with_workers(workers: usize) -> Self {
        Self(Arc::new(StateInner {
            data: Mutex::new(StateData::default()),
            workers: Arc::new(Semaphore::new(workers)),
            changed: Notify::new(),
        }))
    }
}

struct RequestGuard {
    state: Arc<StateInner>,
    id: uuid::Uuid,
    cancel: Arc<Cancellation>,
}
impl Drop for RequestGuard {
    fn drop(&mut self) {
        if let Ok(mut data) = self.state.data.lock() {
            data.requests.remove(&self.id);
        }
        self.state.changed.notify_waiters();
    }
}

struct Permit {
    request: RequestGuard,
    _worker: OwnedSemaphorePermit,
}

/// Held by a source action after all matching preview reads have stopped. No
/// source action may proceed if quiescing times out or returns an error.
pub(crate) struct QuiesceGuard {
    state: Arc<StateInner>,
    file_id: String,
}
impl Drop for QuiesceGuard {
    fn drop(&mut self) {
        if let Ok(mut data) = self.state.data.lock() {
            data.blocked.remove(&self.file_id);
        }
    }
}

impl ThumbnailState {
    #[cfg(test)]
    pub(crate) async fn hold_for_test(&self, file_id: &str) -> Result<impl Send, String> {
        self.acquire(file_id).await
    }
    async fn acquire(&self, file_id: &str) -> Result<Permit, String> {
        let id = uuid::Uuid::new_v4();
        let cancel = Arc::new(Cancellation {
            requested: AtomicBool::new(false),
            notify: Notify::new(),
        });
        {
            let mut data = self
                .0
                .data
                .lock()
                .map_err(|_| "Preview state unavailable.")?;
            if data.blocked.contains(file_id) {
                return Err("File is being modified; preview unavailable.".into());
            }
            if data.requests.len() >= MAX_PENDING_PREVIEWS {
                return Err("Preview queue is full; please retry.".into());
            }
            data.requests.insert(
                id,
                Request {
                    file_id: file_id.to_owned(),
                    cancel: Arc::clone(&cancel),
                },
            );
        }
        let request = RequestGuard {
            state: Arc::clone(&self.0),
            id,
            cancel: Arc::clone(&cancel),
        };
        let worker = tokio::select! {
            result = Arc::clone(&self.0.workers).acquire_owned() => result.map_err(|_| "Preview service unavailable.")?,
            _ = cancel.notify.notified() => return Err("Preview cancelled.".into()),
        };
        if cancel.requested.load(Ordering::Acquire) {
            return Err("Preview cancelled.".into());
        }
        Ok(Permit {
            request,
            _worker: worker,
        })
    }

    /// Cancels queued/running reads and prevents new reads of this catalog ID
    /// until the returned guard is dropped. IDs that alias the same file must
    /// also be quiesced by the caller before modifying a source.
    pub(crate) async fn quiesce(&self, file_id: &str) -> Result<QuiesceGuard, String> {
        self.quiesce_with_timeout(file_id, QUIESCE_TIMEOUT).await
    }

    async fn quiesce_with_timeout(
        &self,
        file_id: &str,
        timeout: Duration,
    ) -> Result<QuiesceGuard, String> {
        let guard = {
            let mut data = self
                .0
                .data
                .lock()
                .map_err(|_| "Preview state unavailable.")?;
            if !data.blocked.insert(file_id.to_owned()) {
                return Err("File is already being modified.".into());
            }
            for request in data
                .requests
                .values()
                .filter(|request| request.file_id == file_id)
            {
                request.cancel.cancel();
            }
            QuiesceGuard {
                state: Arc::clone(&self.0),
                file_id: file_id.to_owned(),
            }
        };
        let wait = async {
            loop {
                let changed = self.0.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                {
                    let data = self
                        .0
                        .data
                        .lock()
                        .map_err(|_| "Preview state unavailable.")?;
                    if !data
                        .requests
                        .values()
                        .any(|request| request.file_id == file_id)
                    {
                        return Ok(guard);
                    }
                }
                changed.await;
            }
        };
        tokio::time::timeout(timeout, wait)
            .await
            .map_err(|_| "Timed out waiting for preview reads to stop.")?
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailPreview {
    data_url: String,
    width: u32,
    height: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewDetails {
    preview: Option<ThumbnailPreview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preview_error: Option<&'static str>,
}

fn details_from_result(result: Result<Option<ThumbnailPreview>, String>) -> PreviewDetails {
    match result {
        Ok(Some(preview)) => PreviewDetails {
            preview: Some(preview),
            preview_error: None,
        },
        Ok(None) => PreviewDetails {
            preview: None,
            preview_error: Some("Preview is not supported for this format yet."),
        },
        Err(_) => PreviewDetails {
            preview: None,
            preview_error: Some("Preview could not be generated."),
        },
    }
}

fn raster_format(path: &Path) -> Option<RasterFormat> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "png" | "apng" => Some(RasterFormat::Png),
        "jpg" | "jpeg" | "jpe" | "jfif" => Some(RasterFormat::Jpeg),
        "webp" => Some(RasterFormat::Webp),
        "tif" | "tiff" => Some(RasterFormat::Tiff),
        "bmp" | "dib" => Some(RasterFormat::Bmp),
        "gif" => Some(RasterFormat::Gif),
        "ppm" => Some(RasterFormat::Ppm),
        "avif" => Some(RasterFormat::Avif),
        "heic" | "heif" => Some(RasterFormat::Heic),
        "jxl" => Some(RasterFormat::Jxl),
        "tga" | "icb" | "vda" | "vst" => Some(RasterFormat::Tga),
        "psd" => Some(RasterFormat::Psd),
        "psb" => Some(RasterFormat::Psb),
        "jp2" => Some(RasterFormat::Jp2),
        "pnm" | "pbm" | "pgm" => Some(RasterFormat::Pnm),
        "pam" => Some(RasterFormat::Pam),
        "ico" => Some(RasterFormat::Ico),
        "dds" => Some(RasterFormat::Dds),
        _ => None,
    }
}

fn decoder_in(root: &Path) -> Result<PathBuf, String> {
    let decoder = root.join("bin").join("imagemagick").join("magick.exe");
    // Never follow a symlink or reparse point for the executable. This path is
    // derived solely from app-owned resources, not from renderer input.
    crate::input_validation::check_path_components(&decoder)
        .map_err(|_| "The bundled preview decoder is unavailable.".to_owned())?;
    if !decoder.is_file() {
        return Err("The bundled preview decoder is unavailable.".into());
    }
    Ok(decoder)
}

fn decoder_path(app: &AppHandle) -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    {
        let _ = app;
        let project = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or("Project root unavailable.")?;
        // In dev use only this checkout's fixed local tool location.
        return decoder_in(project);
    }
    #[cfg(not(debug_assertions))]
    {
        let resources = app
            .path()
            .resource_dir()
            .map_err(|_| "Application resources are unavailable.")?;
        decoder_in(&resources)
    }
}

fn render_file(
    path: &Path,
    decoder: &Path,
    format: RasterFormat,
    cancel: &AtomicBool,
) -> Result<ThumbnailPreview, String> {
    let thumbnail = crate::retry::retry_locked(cancel, || {
        thumbnail::render_raster(
            decoder,
            path,
            format,
            PREVIEW_DIMENSION,
            PREVIEW_BYTES,
            Duration::from_secs(10),
            cancel,
        )
    })
    .map_err(|error| format!("Could not create preview: {error}"))?;
    Ok(ThumbnailPreview {
        data_url: format!("data:image/png;base64,{}", STANDARD.encode(&thumbnail.png)),
        width: thumbnail.width,
        height: thumbnail.height,
    })
}

/// IDs can only be obtained from the main-process drop/picker catalog. No path,
/// executable, output size, or timeout is accepted from the renderer.
#[tauri::command]
pub async fn thumbnail(
    file_id: String,
    window: WebviewWindow,
    app: AppHandle,
    catalog: State<'_, DropState>,
    state: State<'_, ThumbnailState>,
) -> Result<Option<ThumbnailPreview>, String> {
    if window.label() != "main" {
        return Err("Untrusted window.".into());
    }
    if uuid::Uuid::parse_str(&file_id).is_err() {
        return Err("Invalid file identifier.".into());
    }
    let permit = state.acquire(&file_id).await?;
    #[cfg(windows)]
    let (path, catalog_read) = catalog.begin_catalog_read(&file_id)?;
    #[cfg(not(windows))]
    let path = catalog.resolve_id(&file_id)?;
    let Some(format) = raster_format(&path) else {
        return Ok(None);
    };
    let decoder = decoder_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(windows)]
        let _catalog_read = catalog_read;
        render_file(&path, &decoder, format, &permit.request.cancel.requested).map(Some)
    })
    .await
    .map_err(|_| "Preview worker failed.".to_owned())?
}

/// As with thumbnail, only catalog IDs from the main window are accepted.
/// Format/decode failures are reported in the DesktopApi response, while
/// authorization errors remain command errors.
#[tauri::command]
pub async fn preview_details(
    file_id: String,
    window: WebviewWindow,
    app: AppHandle,
    catalog: State<'_, DropState>,
    state: State<'_, ThumbnailState>,
) -> Result<PreviewDetails, String> {
    if window.label() != "main" {
        return Err("Untrusted window.".into());
    }
    if uuid::Uuid::parse_str(&file_id).is_err() {
        return Err("Invalid file identifier.".into());
    }
    Ok(details_from_result(
        thumbnail(file_id, window, app, catalog, state).await,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn preview_details_contract_reports_unsupported_and_failure_without_guessing() {
        let unsupported = serde_json::to_value(details_from_result(Ok(None))).unwrap();
        assert!(unsupported["preview"].is_null());
        assert!(unsupported["previewError"]
            .as_str()
            .unwrap()
            .contains("not supported"));
        let failed = serde_json::to_value(details_from_result(Err("private path".into()))).unwrap();
        assert_eq!(failed["previewError"], "Preview could not be generated.");
        let success = serde_json::to_value(details_from_result(Ok(Some(ThumbnailPreview {
            data_url: "data:image/png;base64,AA==".into(),
            width: 1,
            height: 1,
        }))))
        .unwrap();
        assert_eq!(success["preview"]["width"], 1);
        assert!(success.get("previewError").is_none());
    }
    #[test]
    fn supported_formats_are_explicit_and_case_insensitive() {
        assert!(matches!(
            raster_format(Path::new("photo.JPEG")),
            Some(RasterFormat::Jpeg)
        ));
        assert!(raster_format(Path::new("photo.exr")).is_none());
        assert!(raster_format(Path::new("photo.iff")).is_none());
        assert!(matches!(raster_format(Path::new("photo.JXL")), Some(RasterFormat::Jxl)));
        assert!(matches!(raster_format(Path::new("photo.psd")), Some(RasterFormat::Psd)));
    }
    #[test]
    fn excess_requests_queue_and_eventually_run() {
        tauri::async_runtime::block_on(async {
            let state = ThumbnailState::with_workers(MAX_CONCURRENT_PREVIEWS);
            let mut active = Vec::new();
            for index in 0..MAX_CONCURRENT_PREVIEWS {
                active.push(state.acquire(&format!("active-{index}")).await.unwrap());
            }
            let other = state.clone();
            let queued = tokio::spawn(async move { other.acquire("queued").await });
            tokio::time::timeout(Duration::from_secs(2), async {
                while state.0.data.lock().unwrap().requests.len() != MAX_CONCURRENT_PREVIEWS + 1 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert!(!queued.is_finished());
            drop(active.pop());
            let resumed = tokio::time::timeout(Duration::from_secs(2), queued)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(
                state.0.data.lock().unwrap().requests.len(),
                MAX_CONCURRENT_PREVIEWS
            );
            drop(active);
            drop(resumed);
            assert!(state.0.data.lock().unwrap().requests.is_empty());
        });
    }
    #[test]
    fn many_requests_finish_without_exceeding_worker_limit() {
        tauri::async_runtime::block_on(async {
            let state = ThumbnailState::default();
            let limit = state.0.workers.available_permits();
            assert!((2..=MAX_CONCURRENT_PREVIEWS).contains(&limit));
            let running = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let peak = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let mut tasks = Vec::new();
            for index in 0..24 {
                let (state, running, peak) =
                    (state.clone(), Arc::clone(&running), Arc::clone(&peak));
                tasks.push(tokio::spawn(async move {
                    let permit = state.acquire(&format!("file-{index}")).await.unwrap();
                    let current = running.fetch_add(1, Ordering::AcqRel) + 1;
                    peak.fetch_max(current, Ordering::AcqRel);
                    tokio::time::sleep(Duration::from_millis(2)).await;
                    running.fetch_sub(1, Ordering::AcqRel);
                    drop(permit);
                }));
            }
            for task in tasks {
                tokio::time::timeout(Duration::from_secs(3), task)
                    .await
                    .unwrap()
                    .unwrap();
            }
            assert!(peak.load(Ordering::Acquire) <= limit);
            assert_eq!(state.0.workers.available_permits(), limit);
            assert!(state.0.data.lock().unwrap().requests.is_empty());
        });
    }
    #[test]
    fn quiescing_cancels_waiters_and_waits_for_active_file_read() {
        tauri::async_runtime::block_on(async {
            let state = ThumbnailState::with_workers(2);
            let first = state.acquire("source").await.unwrap();
            let other_file = state.acquire("other").await.unwrap();
            let queued_state = state.clone();
            let queued = tokio::spawn(async move { queued_state.acquire("source").await });
            tokio::time::timeout(Duration::from_secs(2), async {
                while state.0.data.lock().unwrap().requests.len() != 3 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            let quiesce_state = state.clone();
            let quiesce = tokio::spawn(async move { quiesce_state.quiesce("source").await });
            tokio::time::timeout(Duration::from_secs(2), async {
                while !first.request.cancel.requested.load(Ordering::Acquire) {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert!(first.request.cancel.requested.load(Ordering::Acquire));
            assert!(!other_file.request.cancel.requested.load(Ordering::Acquire));
            assert!(state.acquire("source").await.is_err());
            assert!(tokio::time::timeout(Duration::from_secs(2), queued)
                .await
                .unwrap()
                .unwrap()
                .is_err());
            assert!(!quiesce.is_finished());
            drop(first);
            let guard = tokio::time::timeout(Duration::from_secs(2), quiesce)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert!(state.acquire("source").await.is_err());
            drop(guard);
            let resumed = state.acquire("source").await.unwrap();
            drop(resumed);
            drop(other_file);
        });
    }
    #[test]
    fn cancelled_waiter_is_removed_and_quiesce_timeout_fails_closed() {
        tauri::async_runtime::block_on(async {
            let state = ThumbnailState::with_workers(2);
            let first = state.acquire("source").await.unwrap();
            let second = state.acquire("other").await.unwrap();
            let queued_state = state.clone();
            let queued = tokio::spawn(async move { queued_state.acquire("queued").await });
            tokio::task::yield_now().await;
            queued.abort();
            let _ = queued.await;
            assert_eq!(state.0.data.lock().unwrap().requests.len(), 2);
            assert!(state
                .quiesce_with_timeout("source", Duration::from_millis(20))
                .await
                .is_err());
            assert!(first.request.cancel.requested.load(Ordering::Acquire));
            drop(first);
            drop(second);
            let guard = state
                .quiesce_with_timeout("source", Duration::from_millis(100))
                .await
                .unwrap();
            drop(guard);
            assert!(state.0.data.lock().unwrap().requests.is_empty());
        });
    }
    #[test]
    fn renders_using_only_disposable_source_and_fixed_tool() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let Ok(decoder) = decoder_in(root) else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("jxl-command-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("image.ppm");
        let bytes = b"P3\n2 1\n255\n255 0 0 0 255 0\n";
        fs::write(&file, bytes).unwrap();
        let result =
            render_file(&file, &decoder, RasterFormat::Ppm, &AtomicBool::new(false)).unwrap();
        assert_eq!((result.width, result.height), (2, 1));
        assert!(result
            .data_url
            .starts_with("data:image/png;base64,iVBORw0KGgo"));
        assert_eq!(fs::read(&file).unwrap(), bytes);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn renders_additional_common_formats() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let decoder = decoder_in(root).unwrap();
        let dir = std::env::temp_dir().join(format!("jxl-preview-formats-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let cancel = AtomicBool::new(false);
        for extension in ["tga", "psd", "jp2", "jxl", "avif"] {
            let source = dir.join(format!("image.{extension}"));
            crate::process_runner::run_tool(&decoder, &["-size".into(), "8x8".into(), "gradient:red-blue".into(), source.as_os_str().into()], &cancel, Duration::from_secs(30)).unwrap();
            let result = render_file(&source, &decoder, raster_format(&source).unwrap(), &cancel).unwrap();
            assert_eq!((result.width, result.height), (8, 8), "{extension}");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
