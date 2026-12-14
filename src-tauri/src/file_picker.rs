//! Native file selection. No renderer-supplied filesystem path is accepted.
//!
//! This is an intake foundation, not authorization for conversion or deletion.
//! Source identities and output exclusions must be revalidated by the conversion
//! service.
use crate::{
    catalog,
    drop_intake::{self, DropState, IntakeResult},
};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

// The native picker is a convenience filter. The backend catalog remains the
// authoritative allowlist and inspects every selected path independently.
const IMAGE_EXTENSIONS: &[&str] = &[
    "iff", "exr", "avif", "jxr", "wdp", "hdp", "jxl", "jpg", "jpeg", "jpe", "jfif", "png", "apng",
    "gif", "ppm", "pnm", "pfm", "pam", "pgx", "webp", "tif", "tiff", "bmp", "dib", "heic", "heif",
    "jp2", "j2k", "j2c", "jpc", "psd", "psb", "tga", "icb", "vda", "vst", "ico", "cur", "dds",
    "pcx", "qoi", "pbm", "pgm", "xbm", "xpm", "sgi", "rgb", "rgba", "bw", "ras", "sun", "ff",
    "farbfeld", "dcx", "pict", "pct", "six", "sixel", "wbmp", "otb", "mtv", "palm", "pdb", "cal",
    "cals", "mng",
];

#[derive(Default)]
pub struct PickerState(AtomicBool);

pub(crate) struct PickerGuard<'a>(&'a AtomicBool);
impl<'a> PickerGuard<'a> {
    pub(crate) fn acquire(state: &'a PickerState) -> Result<Self, String> {
        state
            .0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "A file selection or scan is already running.".to_string())?;
        Ok(Self(&state.0))
    }
}
impl Drop for PickerGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn validate_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Untrusted window.".into());
    }
    Ok(())
}

async fn scan(paths: Vec<PathBuf>, catalog_state: &DropState) -> Result<IntakeResult, String> {
    if paths.is_empty() || paths.len() > 10_000 {
        return Err("Invalid number of selected paths.".into());
    }
    let scan = catalog_state.begin_scan()?;
    let cancel = scan.cancel.clone();
    let found = tauri::async_runtime::spawn_blocking(move || {
        catalog::discover_cancellable(&paths, &[], &cancel)
    })
    .await
    .map_err(|_| "Could not inspect selected paths.".to_string())?;
    drop_intake::build_result(found, catalog_state)
}

/// The renderer can ask to open a native dialog but cannot choose its result.
#[tauri::command]
pub async fn select_files(
    window: WebviewWindow,
    state: State<'_, PickerState>,
    catalog_state: State<'_, DropState>,
) -> Result<IntakeResult, String> {
    validate_window(&window)?;
    let _guard = PickerGuard::acquire(&state)?;
    let selected = tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("Supported images", IMAGE_EXTENSIONS)
            .blocking_pick_files()
    })
    .await
    .map_err(|_| "Could not open the file picker.".to_string())?;
    let Some(selected) = selected else {
        return Ok(drop_intake::cancelled_result());
    };
    let paths = selected
        .into_iter()
        .map(|path| {
            path.into_path()
                .map_err(|_| "Selected file is not a local path.".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    scan(paths, &catalog_state).await
}

#[tauri::command]
pub async fn select_folder(
    window: WebviewWindow,
    state: State<'_, PickerState>,
    catalog_state: State<'_, DropState>,
) -> Result<IntakeResult, String> {
    validate_window(&window)?;
    let _guard = PickerGuard::acquire(&state)?;
    let selected = tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .blocking_pick_folder()
    })
    .await
    .map_err(|_| "Could not open the folder picker.".to_string())?;
    let Some(selected) = selected else {
        return Ok(drop_intake::cancelled_result());
    };
    let path = selected
        .into_path()
        .map_err(|_| "Selected folder is not a local path.".to_string())?;
    scan(vec![path], &catalog_state).await
}

/// A renderer may request the dialog, but the native picker result alone is
/// used to create the grant. This handler exists only in experimental builds.
#[cfg(all(windows, feature = "experimental-batch"))]
#[tauri::command]
pub async fn select_output_directory(
    window: WebviewWindow,
    state: State<'_, PickerState>,
    catalog_state: State<'_, DropState>,
) -> Result<Option<String>, String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if !crate::batch_adapter::trusted_url(window.label(), &url) {
        return Err("Untrusted window.".into());
    }
    let _guard = PickerGuard::acquire(&state)?;
    let selected = tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .blocking_pick_folder()
    })
    .await
    .map_err(|_| "Could not open the folder picker.")?;
    let Some(selected) = selected else {
        return Ok(None);
    };
    let path = selected
        .into_path()
        .map_err(|_| "Selected folder is not local.")?;
    let display = path
        .to_str()
        .ok_or("Selected folder has invalid characters.")?
        .to_owned();
    catalog_state
        .output_grants()
        .grant_picked(path)
        .map_err(|_| "Selected folder cannot be safely accessed.")?;
    Ok(Some(display))
}

/// Authorize an existing typed folder only after the user confirms its exact
/// path in a native dialog while its directory identity is held stable.
#[cfg(all(windows, feature = "experimental-batch"))]
#[tauri::command]
pub async fn authorize_output_directory(
    path: String,
    window: WebviewWindow,
    state: State<'_, PickerState>,
    catalog_state: State<'_, DropState>,
) -> Result<Option<String>, String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if !crate::batch_adapter::trusted_url(window.label(), &url) {
        return Err("Untrusted window.".into());
    }
    if path.is_empty()
        || path.len() > 32767
        || path.contains('\0')
        || path.contains('\n')
        || path.contains('\r')
    {
        return Err("Invalid output folder.".into());
    }
    let _guard = PickerGuard::acquire(&state)?;
    let grants = catalog_state.output_grants();
    tauri::async_runtime::spawn_blocking(move || {
        confirm_output_folder(PathBuf::from(path), &window, &grants)
    })
    .await
    .map_err(|_| "Output confirmation failed.".to_string())?
}

/// The input folder is resolved from a catalog ID, never a renderer path.
#[cfg(all(windows, feature = "experimental-batch"))]
#[tauri::command]
pub async fn authorize_selected_input_directory(
    file_id: String,
    window: WebviewWindow,
    state: State<'_, PickerState>,
    catalog_state: State<'_, DropState>,
) -> Result<Option<String>, String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if !crate::batch_adapter::trusted_url(window.label(), &url) {
        return Err("Untrusted window.".into());
    }
    if uuid::Uuid::parse_str(&file_id).is_err() {
        return Err("Invalid file identifier.".into());
    }
    let _guard = PickerGuard::acquire(&state)?;
    let (source, lease) = catalog_state.begin_catalog_read(&file_id)?;
    let parent = source
        .parent()
        .ok_or("Input folder unavailable.")?
        .to_owned();
    let grants = catalog_state.output_grants();
    tauri::async_runtime::spawn_blocking(move || {
        let _lease = lease;
        confirm_output_folder(parent, &window, &grants)
    })
    .await
    .map_err(|_| "Output confirmation failed.".to_string())?
}

#[cfg(all(windows, feature = "experimental-batch"))]
fn confirm_output_folder(
    path: PathBuf,
    window: &WebviewWindow,
    grants: &crate::output_directory_grants::OutputDirectoryGrants,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::{MessageDialogButtons, MessageDialogKind};
    let display = path
        .to_str()
        .ok_or("Output folder has invalid characters.")?
        .to_owned();
    let granted = grants
        .grant_after_confirmation(path, |folder| {
            window
                .dialog()
                .message(format!(
                    "Use this folder for converted files?\n\n{}",
                    folder.display()
                ))
                .title("Confirm output folder")
                .kind(MessageDialogKind::Info)
                .buttons(MessageDialogButtons::OkCancel)
                .parent(window)
                .blocking_show()
        })
        .map_err(|_| "Output folder cannot be safely accessed.")?;
    Ok(granted.then_some(display))
}

#[cfg(all(not(windows), feature = "experimental-batch"))]
#[tauri::command]
pub async fn select_output_directory(_window: WebviewWindow) -> Result<Option<String>, String> {
    Err("Safe output folder selection requires Windows.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prevents_parallel_dialogs_and_releases_after_error() {
        let state = PickerState::default();
        let guard = PickerGuard::acquire(&state).unwrap();
        assert!(PickerGuard::acquire(&state).is_err());
        drop(guard);
        assert!(PickerGuard::acquire(&state).is_ok());
    }
    #[test]
    fn picker_filter_matches_backend_allowlist() {
        for ext in IMAGE_EXTENSIONS {
            assert!(
                crate::input_validation::is_supported(&PathBuf::from(format!("fixture.{ext}"))),
                "{ext}"
            );
        }
    }
}
