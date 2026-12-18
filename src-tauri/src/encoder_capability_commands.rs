//! Read-only capability probing for the application-bundled encoder.
use crate::{encoder_capabilities::EncoderCapabilities, process_runner};
use serde::Serialize;
use std::sync::Arc;
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};
#[cfg(not(debug_assertions))]
use tauri::Manager;
use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderCapabilityInfo {
    encoder_path: String,
    supported_options: Vec<String>,
}

#[cfg(test)]
fn bundled_encoder(root: &Path) -> Result<PathBuf, String> {
    let path = root.join("bin").join("cjxl.exe");
    crate::input_validation::check_path_components(&path)
        .map_err(|_| "The bundled encoder is unavailable.".to_owned())?;
    if !path.is_file() {
        return Err("The bundled encoder is unavailable.".into());
    }
    Ok(path)
}

fn encoder_path(app: &AppHandle) -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    {
        let _ = app;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or("Project root unavailable.")?;
        Ok(root.join("bin").join("cjxl.exe"))
    }
    #[cfg(not(debug_assertions))]
    {
        let root = app
            .path()
            .resource_dir()
            .map_err(|_| "Application resources are unavailable.")?;
        Ok(root.join("bin").join("cjxl.exe"))
    }
}

fn probe(path: &Path) -> Result<EncoderCapabilityInfo, String> {
    let output = process_runner::run_tool(
        path,
        &["--help".into(), "-v".into(), "-v".into(), "-v".into()],
        &AtomicBool::new(false),
        Duration::from_secs(30),
    )
    .map_err(|_| "Could not inspect the selected encoder.".to_owned())?;
    let report = format!("{}\n{}", output.stdout, output.stderr);
    let capabilities = EncoderCapabilities::parse(&report).map_err(str::to_owned)?;
    let encoder_path = path
        .to_str()
        .ok_or("Encoder path is not valid Unicode.")?
        .to_owned();
    Ok(EncoderCapabilityInfo {
        encoder_path,
        supported_options: capabilities.options(),
    })
}

#[tauri::command]
pub async fn encoder_capabilities(
    window: WebviewWindow,
    app: AppHandle,
    settings: State<'_, Arc<crate::settings_commands::SettingsService>>,
    grants: State<'_, crate::encoder_grants::EncoderGrants>,
) -> Result<EncoderCapabilityInfo, String> {
    let url = window
        .url()
        .map_err(|_| "This window cannot inspect the encoder.")?;
    if !crate::batch_adapter::trusted_url(window.label(), &url) {
        return Err("This window cannot inspect the encoder.".into());
    }
    let path = encoder_path(&app)?;
    let saved = settings
        .load()
        .map_err(|_| "Could not read encoder settings.")?;
    let (path, grant) = crate::encoder_binding::resolve(&saved, &path, &grants)?;
    tauri::async_runtime::spawn_blocking(move || {
        if grant.is_none() {
            crate::input_validation::check_path_components(&path)
                .map_err(|_| "The bundled encoder is unavailable.")?;
            if !path.is_file() {
                return Err("The bundled encoder is unavailable.".into());
            }
        }
        if let Some(grant) = &grant {
            grant
                .check()
                .map_err(|_| "Encoder authorization expired.")?;
        }
        let result = probe(&path)?;
        if let Some(grant) = &grant {
            grant
                .check()
                .map_err(|_| "Encoder changed during inspection.")?;
        }
        Ok(result)
    })
    .await
    .map_err(|_| "Could not inspect the selected encoder.".to_owned())?
}
#[tauri::command]
pub async fn select_encoder(
    window: WebviewWindow,
    picker: State<'_, crate::file_picker::PickerState>,
    grants: State<'_, crate::encoder_grants::EncoderGrants>,
) -> Result<Option<String>, String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if !crate::batch_adapter::trusted_url(window.label(), &url) {
        return Err("Untrusted window.".into());
    }
    let _guard = crate::file_picker::PickerGuard::acquire(&picker)?;
    let selected = tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("Windows executable", &["exe"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| "Could not open encoder selection.")?;
    let Some(selected) = selected else {
        return Ok(None);
    };
    let path = selected
        .into_path()
        .map_err(|_| "Select a local encoder executable.")?;
    let grants = grants.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let grant = grants
            .authorize_selected(&path)
            .map_err(|_| "Could not safely authorize the selected encoder.")?;
        grant
            .path()
            .to_str()
            .map(|s| Some(s.to_owned()))
            .ok_or_else(|| "Encoder path is not valid Unicode.".to_owned())
    })
    .await
    .map_err(|_| "Could not authorize the selected encoder.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_bundled_encoder_is_rejected() {
        let root = std::env::temp_dir().join(format!("jxl-encoder-test-{}", uuid::Uuid::new_v4()));
        assert!(bundled_encoder(&root).is_err());
    }
    #[test]
    fn probes_project_encoder_and_serializes_desktop_api_shape() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let encoder = bundled_encoder(root).expect("bundled encoder required for this test");
        let result = probe(&encoder).unwrap();
        assert!(result.supported_options.iter().any(|v| v == "--distance"));
        let json = serde_json::to_value(result).unwrap();
        assert_eq!(json["encoderPath"], encoder.to_str().unwrap());
        assert!(json["supportedOptions"].is_array());
    }
    #[cfg(windows)]
    #[test]
    fn only_native_authorized_custom_encoder_can_be_probed() {
        let root = std::env::temp_dir().join(format!("jxl-custom-probe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/cjxl.exe");
        let custom = root.join("custom.exe");
        std::fs::copy(&bundled, &custom).unwrap();
        let settings = crate::settings::Settings::defaults(custom.to_str().unwrap(), 4);
        let grants = crate::encoder_grants::EncoderGrants::default();
        assert!(crate::encoder_binding::resolve(&settings, &bundled, &grants).is_err());
        let selected = grants.authorize_selected(&custom).unwrap();
        let (path, lease) = crate::encoder_binding::resolve(&settings, &bundled, &grants).unwrap();
        let lease = lease.unwrap();
        lease.check().unwrap();
        assert!(probe(&path)
            .unwrap()
            .supported_options
            .iter()
            .any(|v| v == "--distance"));
        lease.check().unwrap();
        assert!(crate::encoder_binding::resolve(
            &settings,
            &bundled,
            &crate::encoder_grants::EncoderGrants::default()
        )
        .is_err());
        drop(lease);
        drop(selected);
        drop(grants);
        std::fs::remove_dir_all(root).unwrap();
    }
}
