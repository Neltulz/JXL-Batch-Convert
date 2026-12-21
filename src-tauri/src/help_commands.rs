//! Open only the application's fixed support destinations.
use serde::Deserialize;
use tauri::WebviewWindow;

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HelpDestination { Project, Releases, Issues }

impl HelpDestination {
    fn url(&self) -> &'static str {
        match self {
            Self::Project => "https://github.com/Neltulz/JXL-Batch-Convert",
            Self::Releases => "https://github.com/Neltulz/JXL-Batch-Convert/releases",
            Self::Issues => "https://github.com/Neltulz/JXL-Batch-Convert/issues/new/choose",
        }
    }
}

#[tauri::command]
pub fn open_help_link(window: WebviewWindow, destination: HelpDestination) -> Result<(), String> {
    crate::settings_open_commands::validate(&window)?;
    open_url(destination.url())
}

#[cfg(windows)]
fn open_url(url: &str) -> Result<(), String> {
    use std::ptr;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(hwnd: *mut core::ffi::c_void, operation: *const u16,
            file: *const u16, parameters: *const u16, directory: *const u16, show: i32) -> isize;
    }
    let wide: Vec<u16> = url.encode_utf16().chain([0]).collect();
    let result = unsafe { ShellExecuteW(ptr::null_mut(), ptr::null(), wide.as_ptr(), ptr::null(), ptr::null(), 1) };
    if result <= 32 { Err("Could not open the support page in your browser.".into()) } else { Ok(()) }
}

#[cfg(not(windows))]
fn open_url(_: &str) -> Result<(), String> {
    Err("Opening support pages is currently supported on Windows only.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_fixed_help_destinations_are_accepted() {
        for (name, suffix) in [("project", "JXL-Batch-Convert"), ("releases", "releases"), ("issues", "issues/new/choose")] {
            let destination: HelpDestination = serde_json::from_value(name.into()).unwrap();
            assert!(destination.url().starts_with("https://github.com/Neltulz/JXL-Batch-Convert"));
            assert!(destination.url().ends_with(suffix));
        }
        assert!(serde_json::from_value::<HelpDestination>("https://example.com".into()).is_err());
    }
}
