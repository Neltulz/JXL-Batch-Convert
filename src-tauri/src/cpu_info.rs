//! CPU information and conservative concurrency recommendations.
//!
//! These values are suggestions, not limits or guarantees. The caller still
//! needs to enforce memory, disk, and per-job resource constraints.

use serde::Serialize;

/// Matches the renderer's `AppInfo.cpu` shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuInfo {
    pub model: String,
    pub logical_threads: usize,
    pub recommended_jobs: usize,
}

/// Matches the existing Electron default: half the available logical CPUs,
/// capped at eight jobs and never less than one.
pub fn recommended_job_count(logical_threads: usize) -> usize {
    (logical_threads.max(1) / 2).clamp(1, 8)
}

/// Divide CPU threads among jobs actually admitted by the scheduler.
pub fn balanced_encoder_threads(logical_threads: usize, active_jobs: usize) -> usize {
    (logical_threads.max(1) / active_jobs.max(1)).clamp(1, 64)
}

/// Match the Electron preview worker budget.
pub fn thumbnail_budget(logical_threads: usize) -> (usize, usize) {
    let threads = if logical_threads >= 4 { 2 } else { 1 };
    let concurrency = (logical_threads / (2 * threads)).clamp(1, 4);
    (threads, concurrency)
}

pub fn detect_cpu() -> CpuInfo {
    let logical_threads = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    CpuInfo {
        model: normalized_model(cpu_model().as_deref()),
        logical_threads,
        recommended_jobs: recommended_job_count(logical_threads),
    }
}

fn normalized_model(model: Option<&str>) -> String {
    model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown CPU")
        .to_owned()
}

#[cfg(windows)]
fn cpu_model() -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            key: isize,
            subkey: *const u16,
            value: *const u16,
            flags: u32,
            value_type: *mut u32,
            data: *mut std::ffi::c_void,
            data_size: *mut u32,
        ) -> i32;
    }
    const HKEY_LOCAL_MACHINE: isize = 0x80000002u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    const MAX_BYTES: u32 = 16 * 1024;
    fn wide(value: &str) -> Vec<u16> {
        OsStr::new(value).encode_wide().chain(Some(0)).collect()
    }
    let subkey = wide(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
    let name = wide("ProcessorNameString");
    let mut length = 0u32;
    // Size is queried first and capped before allocating. The registry is
    // consulted for display only; failures must not prevent startup.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut length,
        )
    };
    if status != 0 || length == 0 || length > MAX_BYTES || length % 2 != 0 {
        return None;
    }
    let mut buffer = vec![0u16; (length / 2) as usize];
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut length,
        )
    };
    if status != 0 || length > MAX_BYTES || length % 2 != 0 {
        return None;
    }
    buffer.truncate((length / 2) as usize);
    let end = buffer.iter().position(|v| *v == 0).unwrap_or(buffer.len());
    String::from_utf16(&buffer[..end]).ok()
}

#[cfg(not(windows))]
fn cpu_model() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_existing_job_recommendations() {
        assert_eq!(
            [1, 2, 4, 8, 16, 64].map(recommended_job_count),
            [1, 1, 2, 4, 8, 8]
        );
        assert_eq!(recommended_job_count(0), 1);
        assert_eq!(recommended_job_count(usize::MAX), 8);
    }

    #[test]
    fn balances_threads_for_actual_admitted_jobs() {
        assert_eq!(balanced_encoder_threads(16, 8), 2);
        assert_eq!(balanced_encoder_threads(16, 4), 4);
        assert_eq!(balanced_encoder_threads(256, 1), 64);
        assert_eq!(balanced_encoder_threads(0, 0), 1);
        assert_eq!(balanced_encoder_threads(4, 12), 1);
    }

    #[test]
    fn bounds_preview_workers() {
        assert_eq!(thumbnail_budget(1), (1, 1));
        assert_eq!(thumbnail_budget(4), (2, 1));
        assert_eq!(thumbnail_budget(16), (2, 4));
        assert_eq!(thumbnail_budget(128), (2, 4));
    }

    #[test]
    fn provides_fallback_and_typed_renderer_fields() {
        assert_eq!(normalized_model(Some("  \t")), "Unknown CPU");
        assert_eq!(normalized_model(Some("  Example CPU  ")), "Example CPU");
        let actual = detect_cpu();
        assert!(actual.logical_threads >= 1);
        assert_eq!(
            actual.recommended_jobs,
            recommended_job_count(actual.logical_threads)
        );
        let json = serde_json::to_value(actual).unwrap();
        assert!(json["model"].is_string());
        assert!(json["logicalThreads"].is_number());
        assert!(json["recommendedJobs"].is_number());
    }
}
