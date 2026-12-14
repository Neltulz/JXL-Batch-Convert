//! Narrow, experimental IFF preview command. No source mutation or arbitrary paths.
use crate::{drop_intake::DropState, encoder_arguments::EncoderSettings, settings::Settings};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tokio::sync::Semaphore;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    file_id: String,
    settings: Settings,
    #[serde(default)]
    iff_alpha: Option<crate::per_file_settings::IffAlpha>,
    #[serde(default)]
    exr_selection: Option<crate::per_file_settings::ExrSelection>,
    #[serde(default)]
    jxr_assume_srgb: Option<bool>,
}
pub struct PreviewState {
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
    workers: Arc<Semaphore>,
}
impl Default for PreviewState {
    fn default() -> Self {
        Self {
            active: Mutex::new(HashMap::new()),
            workers: Arc::new(Semaphore::new(2)),
        }
    }
}
fn window_ok(window: &WebviewWindow) -> Result<(), String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    let trusted = url.username().is_empty()
        && url.password().is_none()
        && match (url.scheme(), url.host_str(), url.port()) {
            ("tauri", Some("localhost"), None)
            | ("http" | "https", Some("tauri.localhost"), None) => true,
            ("http", Some("127.0.0.1"), Some(1420)) if cfg!(debug_assertions) => true,
            _ => false,
        };
    if window.label() == "main" && trusted {
        Ok(())
    } else {
        Err("Untrusted window.".into())
    }
}
fn tool(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = root.join("bin").join(relative);
    crate::input_validation::check_path_components(&path)
        .map_err(|_| "Bundled preview tool unavailable.".to_owned())?;
    if !path.is_file() {
        return Err("Bundled preview tool unavailable.".into());
    }
    Ok(path)
}
/// Hold each parent without delete sharing before creating the next child.
/// The returned guard keeps the full chain locked for the preview worker.
fn secure_cache(path: &Path) -> std::io::Result<crate::output_commit::journal_io::LockedDirectory> {
    if !path.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Cache path must be absolute",
        ));
    }
    let mut current = PathBuf::new();
    let mut guard = None;
    for part in path.components() {
        match part {
            Component::Prefix(_) => current.push(part.as_os_str()),
            Component::RootDir => {
                current.push(part.as_os_str());
                guard = Some(crate::output_commit::journal_io::LockedDirectory::open(
                    &current,
                )?);
            }
            Component::Normal(name) => {
                if guard.is_none() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "Missing cache root",
                    ));
                }
                current.push(name);
                match fs::create_dir(&current) {
                    Ok(()) => (),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                    Err(e) => return Err(e),
                }
                let next = crate::output_commit::journal_io::LockedDirectory::open(&current)?;
                guard = Some(next);
            }
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Invalid cache component",
                ))
            }
        }
    }
    guard.ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "Missing cache directory")
    })
}
fn resource_root(app: &AppHandle) -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    {
        let _ = app;
        Ok(Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or("Project root unavailable.")?
            .to_owned())
    }
    #[cfg(not(debug_assertions))]
    {
        app.path()
            .resource_dir()
            .map_err(|_| "Application resources unavailable.".to_owned())
    }
}
#[tauri::command]
pub async fn color_previews(
    request: Request,
    window: WebviewWindow,
    app: AppHandle,
    catalog: State<'_, DropState>,
    state: State<'_, Arc<PreviewState>>,
) -> Result<serde_json::Value, String> {
    window_ok(&window)?;
    if uuid::Uuid::parse_str(&request.file_id).is_err() {
        return Err("Invalid file identifier.".into());
    }
    #[cfg(windows)]
    let (source, catalog_read) = catalog.begin_catalog_read(&request.file_id)?;
    #[cfg(not(windows))]
    let source = catalog.resolve_id(&request.file_id)?;
    let extension = source
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_jxr = matches!(extension.as_str(), "jxr" | "wdp" | "hdp");
    if extension != "iff"
        && !(cfg!(feature = "experimental-exr-preview") && extension == "exr")
        && !(cfg!(feature = "experimental-jxr-preview") && is_jxr)
    {
        return Err("Preview requires an authorized supported source.".into());
    }
    if (extension == "iff"
        && (request.exr_selection.is_some() || request.jxr_assume_srgb.is_some()))
        || (extension == "exr"
            && (request.iff_alpha.is_some()
                || request.exr_selection.is_none()
                || request.jxr_assume_srgb.is_some()))
        || (is_jxr
            && (request.iff_alpha.is_some()
                || request.exr_selection.is_some()
                || request.jxr_assume_srgb != Some(true)))
    {
        return Err("Invalid source preview choices.".into());
    }
    let settings: EncoderSettings = serde_json::from_value(
        serde_json::to_value(&request.settings).map_err(|_| "Invalid settings.")?,
    )
    .map_err(|_| "Invalid encoding settings.")?;
    let root = resource_root(&app)?;
    let (encoder, decoder, inspector) = (
        tool(&root, "cjxl.exe")?,
        tool(&root, "djxl.exe")?,
        tool(&root, "jxlinfo.exe")?,
    );
    #[cfg(feature = "experimental-exr-preview")]
    let helper = if extension == "exr" {
        Some(tool(&root, "exr-alpha.exe")?)
    } else {
        None
    };
    #[cfg(feature = "experimental-jxr-preview")]
    let jxr_helper = if is_jxr {
        Some(tool(&root, "jxr-preview.exe")?)
    } else {
        None
    };
    #[cfg(any(
        feature = "experimental-exr-preview",
        feature = "experimental-jxr-preview"
    ))]
    let catalog_view = catalog.catalog_view();
    let cache = app
        .path()
        .app_cache_dir()
        .map_err(|_| "Preview cache unavailable.")?
        .join(if extension == "exr" {
            "exr-previews"
        } else {
            "iff-previews"
        });
    let permit = state
        .workers
        .clone()
        .try_acquire_owned()
        .map_err(|_| "Preview workers are busy; retry shortly.")?;
    let cancellation = Arc::new(AtomicBool::new(false));
    {
        let mut active = state
            .active
            .lock()
            .map_err(|_| "Preview service unavailable.")?;
        if active.contains_key(&request.file_id) {
            return Err("A preview is already running for this file.".into());
        }
        active.insert(request.file_id.clone(), cancellation.clone());
    }
    let inner = state.inner().clone();
    let file_id = request.file_id;
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        #[cfg(windows)]
        let _catalog_read = catalog_read;
        struct Cleanup {
            state: Arc<PreviewState>,
            id: String,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                if let Ok(mut active) = self.state.active.lock() {
                    active.remove(&self.id);
                }
            }
        }
        let _cleanup = Cleanup {
            state: inner,
            id: file_id.clone(),
        };
        #[cfg(feature = "experimental-jxr-preview")]
        if is_jxr {
            let previews = crate::jxr_preview_adapter::inspect(
                &catalog_view,
                &file_id,
                jxr_helper.as_deref().ok_or("JPEG XR helper unavailable.")?,
                true,
                &cancellation,
            )
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::InvalidInput | std::io::ErrorKind::Unsupported => e.to_string(),
                std::io::ErrorKind::Interrupted => "Preview cancelled.".to_owned(),
                _ => "JPEG XR preview could not be completed.".to_owned(),
            })?;
            return serde_json::to_value(previews)
                .map_err(|_| "Preview serialization failed.".to_owned());
        }
        let _cache_guard =
            secure_cache(&cache).map_err(|_| "Preview cache path is unsafe or unavailable.")?;
        #[cfg(feature = "experimental-exr-preview")]
        if extension == "exr" {
            let selection = request
                .exr_selection
                .ok_or("EXR channel selection required.")?;
            let previews = crate::exr_preview_adapter::inspect(
                &catalog_view,
                &file_id,
                &selection.layer,
                &cache,
                &crate::exr_bounded_preview::Tools {
                    helper: helper.as_deref().ok_or("EXR helper unavailable.")?,
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector,
                },
                &settings,
                &cancellation,
                Duration::from_secs(120),
            )
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::InvalidInput | std::io::ErrorKind::Unsupported => e.to_string(),
                std::io::ErrorKind::Interrupted => "Preview cancelled.".to_owned(),
                _ => "EXR preview could not be completed.".to_owned(),
            })?;
            return serde_json::to_value(previews)
                .map_err(|_| "Preview serialization failed.".to_owned());
        }
        let alpha = request.iff_alpha.map(|value| match value {
            crate::per_file_settings::IffAlpha::Straight => {
                crate::iff_safe_preview::AlphaAssociation::Straight
            }
            crate::per_file_settings::IffAlpha::Premultiplied => {
                crate::iff_safe_preview::AlphaAssociation::Premultiplied
            }
        });
        let previews = crate::iff_bounded_preview::inspect_source(
            &source,
            &cache,
            crate::iff_safe_preview::Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &settings,
            alpha,
            &cancellation,
            Duration::from_secs(120),
        )
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::InvalidInput | std::io::ErrorKind::Unsupported => e.to_string(),
            std::io::ErrorKind::Interrupted => "Preview cancelled.".to_owned(),
            _ => "IFF preview could not be completed.".to_owned(),
        })?;
        serde_json::to_value(previews).map_err(|_| "Preview serialization failed.".to_owned())
    })
    .await
    .map_err(|_| "Preview worker failed.".to_owned())?
}
#[tauri::command]
pub fn cancel_color_previews(
    file_id: String,
    window: WebviewWindow,
    catalog: State<'_, DropState>,
    state: State<'_, Arc<PreviewState>>,
) -> Result<(), String> {
    window_ok(&window)?;
    if uuid::Uuid::parse_str(&file_id).is_err() {
        return Err("Invalid file identifier.".into());
    }
    catalog.resolve_id(&file_id)?;
    let active = state
        .active
        .lock()
        .map_err(|_| "Preview service unavailable.")?;
    if let Some(cancel) = active.get(&file_id) {
        cancel.store(true, Ordering::Release);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn request_rejects_paths_and_invalid_settings() {
        let settings = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        let valid = serde_json::json!({"fileId":"catalog-id","settings":settings});
        assert!(serde_json::from_value::<Request>(valid.clone()).is_ok());
        let mut exr = valid.clone();
        exr["exrSelection"] = serde_json::json!({"layer":""});
        assert!(serde_json::from_value::<Request>(exr.clone()).is_ok());
        exr["exrSelection"]["unexpected"] = true.into();
        assert!(serde_json::from_value::<Request>(exr).is_err());
        let mut jxr = valid.clone();
        jxr["jxrAssumeSrgb"] = true.into();
        assert!(serde_json::from_value::<Request>(jxr.clone()).is_ok());
        jxr["jxrAssumeSrgb"] = "true".into();
        assert!(serde_json::from_value::<Request>(jxr).is_err());
        let mut with_path = valid.clone();
        with_path["path"] = "C:\\arbitrary.iff".into();
        assert!(serde_json::from_value::<Request>(with_path).is_err());
        let mut invalid = valid;
        invalid["settings"]["effort"] = 999.into();
        assert!(serde_json::from_value::<Request>(invalid).is_err());
    }
    #[test]
    fn concurrency_is_bounded_and_permits_returned() {
        let state = PreviewState::default();
        let first = state.workers.clone().try_acquire_owned().unwrap();
        let second = state.workers.clone().try_acquire_owned().unwrap();
        assert!(state.workers.clone().try_acquire_owned().is_err());
        drop(first);
        assert!(state.workers.clone().try_acquire_owned().is_ok());
        drop(second);
    }
    #[test]
    fn unknown_tool_cannot_be_selected() {
        let root = std::env::temp_dir().join(format!("jxl-iff-command-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        assert!(tool(&root, "cjxl.exe").is_err());
        fs::remove_dir(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn cache_rejects_junction_and_locks_ancestors_against_swap() {
        let root = std::env::temp_dir().join(format!("jxl-iff-cache-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let outside = root.join("outside");
        fs::create_dir(&outside).unwrap();
        let link = root.join("junction");
        let status = std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(secure_cache(&link.join("must-not-exist")).is_err());
        assert!(!outside.join("must-not-exist").exists());
        let cache = root.join("real").join("cache");
        let guard = secure_cache(&cache).unwrap();
        assert!(fs::rename(root.join("real"), root.join("swapped")).is_err());
        drop(guard);
        fs::remove_dir(&cache).unwrap();
        fs::remove_dir(root.join("real")).unwrap();
        fs::remove_dir(&link).unwrap();
        fs::remove_dir(outside).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
