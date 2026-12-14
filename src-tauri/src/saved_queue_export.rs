//! Build a saved queue only from IDs already present in the native catalog.
//! This foundation neither opens a dialog nor writes or converts sources.
use crate::{drop_intake::DropState, saved_queue_schema, source_identity::SourceSnapshot};
use serde_json::{Map, Value};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

pub struct Item {
    id: String,
    path: PathBuf,
    relative: PathBuf,
}
pub struct Export {
    items: Vec<Item>,
    settings: Value,
    options: Map<String, Value>,
}

pub fn resolve(request: Value, catalog: &DropState) -> Result<Export, &'static str> {
    let object = request.as_object().ok_or("Invalid queue request.")?;
    if object.keys().any(|k| {
        !matches!(
            k.as_str(),
            "fileIds"
                | "settings"
                | "colorInterpretations"
                | "encodingOverrides"
                | "exrSelections"
                | "reviewedSourceIdentities"
                | "iffAlphaAssociations"
        )
    }) {
        return Err("Invalid queue request.");
    }
    let settings = object
        .get("settings")
        .ok_or("Missing queue settings.")?
        .clone();
    crate::settings::Settings::parse(settings.clone()).map_err(|_| "Invalid queue settings.")?;
    let ids = object
        .get("fileIds")
        .and_then(Value::as_array)
        .ok_or("Missing queue files.")?;
    if ids.len() > 10_000 {
        return Err("Too many queue files.");
    }
    let mut seen = HashSet::new();
    let mut items = Vec::with_capacity(ids.len());
    for value in ids {
        let id = value.as_str().ok_or("Invalid file identifier.")?;
        if uuid::Uuid::parse_str(id).is_err() || !seen.insert(id.to_owned()) {
            return Err("Invalid or duplicate file identifier.");
        }
        let (path, relative) = catalog
            .resolve_queue_entry(id)
            .map_err(|_| "Queue file is not authorized.")?;
        items.push(Item {
            id: id.to_owned(),
            path,
            relative,
        });
    }
    let mut options = Map::new();
    for key in [
        "colorInterpretations",
        "encodingOverrides",
        "exrSelections",
        "reviewedSourceIdentities",
        "iffAlphaAssociations",
    ] {
        if let Some(value) = object.get(key) {
            let map = value
                .as_object()
                .ok_or("Invalid per-file queue settings.")?;
            if map.len() > 10_000 || map.keys().any(|id| !seen.contains(id)) {
                return Err("Per-file settings refer to an unauthorized file.");
            }
            options.insert(key.to_owned(), value.clone());
        }
    }
    Ok(Export {
        items,
        settings,
        options,
    })
}

/// Fingerprinting can be slow; call only from bounded blocking work. Each saved
/// choice is carried through schema validation, never silently dropped.
pub fn build(export: Export, cancel: &AtomicBool) -> Result<Vec<u8>, &'static str> {
    let mut files = Vec::with_capacity(export.items.len());
    for item in export.items {
        if cancel.load(Ordering::Acquire) {
            return Err("Queue saving was cancelled.");
        }
        let snapshot = SourceSnapshot::capture(&item.path, cancel)
            .map_err(|_| "Could not verify a queue source.")?;
        let path = item.path.to_str().ok_or("Invalid queue path.")?;
        let relative = item
            .relative
            .to_str()
            .ok_or("Invalid relative directory.")?;
        let mut entry = Map::new();
        entry.insert("path".into(), path.into());
        entry.insert("relativeDirectory".into(), relative.into());
        let identity =
            serde_json::to_value(&snapshot.identity).map_err(|_| "Invalid source identity.")?;
        entry.insert("identity".into(), identity.clone());
        for (map_key, entry_key) in [
            ("colorInterpretations", "colorInterpretation"),
            ("encodingOverrides", "encodingOverrides"),
            ("exrSelections", "exrSelection"),
            ("reviewedSourceIdentities", "reviewedSourceIdentity"),
            ("iffAlphaAssociations", "iffAlpha"),
        ] {
            if let Some(value) = export
                .options
                .get(map_key)
                .and_then(|v| v.get(&item.id))
                .filter(|v| !v.is_null())
            {
                if entry_key == "reviewedSourceIdentity" && value != &identity {
                    return Err("Reviewed source changed; review it again.");
                }
                entry.insert(entry_key.into(), value.clone());
            }
        }
        files.push(Value::Object(entry));
    }
    let bytes = serde_json::to_vec(
        &serde_json::json!({"version":3,"settings":export.settings,"files":files}),
    )
    .map_err(|_| "Could not prepare queue.")?;
    if cancel.load(Ordering::Acquire) {
        return Err("Queue saving was cancelled.");
    }
    saved_queue_schema::parse(&bytes)
        .map_err(|_| "Queue contains unsupported per-file settings.")?;
    Ok(bytes)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn export_preserves_authorized_relative_folder_and_per_file_settings() {
        let root = std::env::temp_dir().join(format!("jxl-queue-export-{}", uuid::Uuid::new_v4()));
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let path = nested.join("image.exr");
        std::fs::write(&path, b"fixture").unwrap();
        let state = DropState::default();
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&[root.clone()], &[]),
            &state,
        )
        .unwrap();
        let intake = serde_json::to_value(intake).unwrap();
        let id = intake["files"][0]["id"].as_str().unwrap();
        let request = serde_json::json!({"fileIds":[id],"settings":crate::settings::Settings::defaults("encoder", 4),"colorInterpretations":{id:"linear-srgb"},"encodingOverrides":{id:{"effort":5,"distance":1.5}},"exrSelections":{id:{"layer":"beauty"}}});
        assert!(build(
            resolve(request.clone(), &state).unwrap(),
            &AtomicBool::new(true)
        )
        .is_err());
        let result = build(
            resolve(request.clone(), &state).unwrap(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let saved: Value = serde_json::from_slice(&result).unwrap();
        assert_eq!(saved["files"][0]["relativeDirectory"], "nested");
        assert_eq!(saved["files"][0]["colorInterpretation"], "linear-srgb");
        assert_eq!(saved["files"][0]["encodingOverrides"]["effort"], 5);
        assert_eq!(saved["files"][0]["exrSelection"]["layer"], "beauty");
        let mut bad = request;
        bad["fileIds"][0] = uuid::Uuid::new_v4().to_string().into();
        assert!(resolve(bad, &state).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"fixture");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(nested).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
