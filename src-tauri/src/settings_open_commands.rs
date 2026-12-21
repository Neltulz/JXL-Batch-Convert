//! Open only application-owned settings locations.
use std::{path::Path, sync::Arc};
use tauri::{State, WebviewWindow};

pub(crate) fn validate(window: &WebviewWindow) -> Result<(), String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    let trusted = window.label() == "main"
        && url.username().is_empty()
        && url.password().is_none()
        && match (url.scheme(), url.host_str(), url.port()) {
            ("tauri", Some("localhost"), None)
            | ("http" | "https", Some("tauri.localhost"), None) => true,
            ("http", Some("127.0.0.1"), Some(1420)) if cfg!(debug_assertions) => true,
            _ => false,
        };
    if trusted {
        Ok(())
    } else {
        Err("Untrusted window.".into())
    }
}

#[cfg(windows)]
fn open_path(path: &Path) -> Result<(), String> {
    use std::{os::windows::ffi::OsStrExt, ptr};
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    if wide[..wide.len() - 1].contains(&0) {
        return Err("Invalid path.".into());
    }
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            ptr::null(),
            wide.as_ptr(),
            ptr::null(),
            ptr::null(),
            1,
        )
    };
    if result <= 32 {
        Err("Unable to open application data.".into())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn open_path(_path: &Path) -> Result<(), String> {
    Err("Opening application data is currently supported on Windows only.".into())
}

#[tauri::command]
pub fn open_settings(
    window: WebviewWindow,
    service: State<'_, Arc<crate::settings_commands::SettingsService>>,
) -> Result<(), String> {
    validate(&window)?;
    open_path(&service.ensure_settings_file()?)
}

#[tauri::command]
pub fn open_user_data(
    window: WebviewWindow,
    service: State<'_, Arc<crate::settings_commands::SettingsService>>,
) -> Result<(), String> {
    validate(&window)?;
    std::fs::create_dir_all(service.directory())
        .map_err(|_| "Unable to create application data directory.")?;
    open_path(service.directory())
}
