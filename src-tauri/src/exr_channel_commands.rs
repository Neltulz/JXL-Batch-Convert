//! Read-only, authorized-ID EXR channel discovery. No conversion or action.
use crate::{
    drop_intake::DropState,
    exr_inspection,
    source_identity::{SourceIdentity, SourceSnapshot},
};
use serde::Serialize;
use std::{
    io::Read,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::Duration,
};
use tauri::{State, WebviewWindow};
use tokio::sync::Semaphore;

const MAX_HEADER_BYTES: u64 = 4 * 1024 * 1024;
const MAX_SOURCE_BYTES: u64 = 1024 * 1024 * 1024;
static WORKERS: OnceLock<Arc<Semaphore>> = OnceLock::new();
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelGroup {
    layer: String,
    channels: Vec<String>,
    omitted_channels: Vec<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelDiscovery {
    groups: Vec<ChannelGroup>,
    channels: Vec<String>,
    source_identity: SourceIdentity,
}

#[cfg(windows)]
fn discover(path: &Path, cancel: &AtomicBool) -> Result<ChannelDiscovery, String> {
    crate::input_validation::check_path_components(path)
        .map_err(|_| "EXR source unavailable or unsafe.")?;
    if std::fs::metadata(path)
        .map_err(|_| "EXR source unavailable.")?
        .len()
        > MAX_SOURCE_BYTES
    {
        return Err("EXR source exceeds the inspection limit.".into());
    }
    let snapshot =
        SourceSnapshot::capture(path, cancel).map_err(|_| "EXR source could not be verified.")?;
    if snapshot.identity.size > MAX_SOURCE_BYTES {
        return Err("EXR source exceeds the inspection limit.".into());
    }
    let pin = snapshot
        .pin_read_only(cancel)
        .map_err(|_| "EXR source could not be pinned.")?;
    let mut data = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| "EXR source unavailable.")?
        .take(MAX_HEADER_BYTES)
        .read_to_end(&mut data)
        .map_err(|_| "EXR header could not be read.")?;
    if cancel.load(Ordering::Acquire) {
        return Err("EXR channel inspection cancelled.".into());
    }
    let discovered = exr_inspection::discover_channels(&data)
        .map_err(|_| "EXR channel layout is unsupported or invalid.")?;
    pin.assert_unchanged(cancel)
        .map_err(|_| "EXR source changed during inspection.")?;
    snapshot
        .assert_unchanged(cancel)
        .map_err(|_| "EXR source changed during inspection.")?;
    Ok(ChannelDiscovery {
        groups: discovered
            .groups
            .into_iter()
            .map(|g| ChannelGroup {
                layer: g.layer,
                channels: g.channels,
                omitted_channels: g.omitted_channels,
            })
            .collect(),
        channels: discovered.channels,
        source_identity: snapshot.identity.clone(),
    })
}
#[cfg(not(windows))]
fn discover(_: &Path, _: &AtomicBool) -> Result<ChannelDiscovery, String> {
    Err("EXR channel inspection requires Windows.".into())
}

#[tauri::command]
pub async fn exr_channels(
    file_id: String,
    window: WebviewWindow,
    catalog: State<'_, DropState>,
) -> Result<ChannelDiscovery, String> {
    if window.label() != "main" {
        return Err("Untrusted window.".into());
    }
    if uuid::Uuid::parse_str(&file_id).is_err() {
        return Err("Invalid file identifier.".into());
    }
    let permit = WORKERS
        .get_or_init(|| Arc::new(Semaphore::new(2)))
        .clone()
        .try_acquire_owned()
        .map_err(|_| "EXR channel inspection is busy; retry shortly.".to_owned())?;
    #[cfg(windows)]
    let (path, lease) = catalog.begin_catalog_read(&file_id)?;
    #[cfg(not(windows))]
    let path = catalog.resolve_id(&file_id)?;
    if path
        .extension()
        .and_then(|v| v.to_str())
        .is_none_or(|v| !v.eq_ignore_ascii_case("exr"))
    {
        return Err("Channel inspection requires an EXR source.".into());
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let task = tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        #[cfg(windows)]
        let _lease = lease;
        discover(&path, &worker_cancel)
    });
    match tokio::time::timeout(Duration::from_secs(30), task).await {
        Ok(result) => result.map_err(|_| "EXR channel inspection failed.".to_owned())?,
        Err(_) => {
            cancel.store(true, Ordering::Release);
            Err("EXR channel inspection timed out.".into())
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn real_exr_reports_bounded_channels_and_source_identity() {
        let root = std::env::temp_dir().join(format!("jxl-exr-channels-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/oiiotool.exe");
        crate::process_runner::run_tool(
            &tool,
            &[
                "--create".into(),
                "2x2".into(),
                "4".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                source.as_os_str().to_owned(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(15),
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        let info = discover(&source, &AtomicBool::new(false)).unwrap();
        assert!(info.channels.iter().any(|v| v == "R"));
        assert!(info.channels.iter().any(|v| v == "A"));
        let value = serde_json::to_value(info).unwrap();
        assert!(value["groups"].is_array());
        assert!(value["sourceIdentity"]["sha256"].is_string());
        assert_eq!(fs::read(&source).unwrap(), before);
        assert!(discover(&source, &AtomicBool::new(true)).is_err());
        let mut unsupported = before.clone();
        unsupported[5] |= 0x02; // multipart/tiled flag rejected by the parser
        fs::write(&source, unsupported).unwrap();
        assert!(discover(&source, &AtomicBool::new(false)).is_err());
        fs::write(&source, b"not exr").unwrap();
        assert!(discover(&source, &AtomicBool::new(false)).is_err());
        fs::remove_file(source).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
