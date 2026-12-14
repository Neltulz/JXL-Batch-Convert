//! Assess a picker-selected, validated queue without authorizing file mutation.
use crate::{
    catalog::{IntakeError, IntakeResult, SourceFile},
    saved_queue_schema,
    source_identity::SourceSnapshot,
};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

pub struct Accepted {
    pub path: PathBuf,
    pub choices: Value,
}
pub struct Assessed {
    pub discovery: IntakeResult,
    pub accepted: Vec<Accepted>,
    pub settings: Value,
}

/// Run on a blocking worker. Every current identity must match the saved one;
/// older manifests and changed/unreadable sources are returned as per-file errors.
pub fn assess(bytes: &[u8], cancel: &AtomicBool) -> Result<Assessed, &'static str> {
    let parsed = saved_queue_schema::parse(bytes)?;
    let raw: Value = serde_json::from_slice(bytes).map_err(|_| "Invalid queue schema.")?;
    let entries = raw["files"].as_array().ok_or("Invalid queue schema.")?;
    let settings = serde_json::to_value(parsed.settings).map_err(|_| "Invalid queue settings.")?;
    let mut result = Assessed {
        discovery: IntakeResult::default(),
        accepted: Vec::new(),
        settings,
    };
    for (entry, raw) in parsed.files.into_iter().zip(entries) {
        if cancel.load(Ordering::Acquire) {
            return Err("Queue loading was cancelled.");
        }
        let path = PathBuf::from(&entry.path);
        let evaluate = || -> Result<SourceFile, &'static str> {
            if parsed.version != 3 {
                return Err("Older queue has no source identities; add this file manually.");
            }
            if !crate::input_validation::is_supported(&path) {
                return Err("Unsupported source format.");
            }
            crate::input_validation::check_path_components(&path)
                .map_err(|_| "Source path is unavailable or unsafe.")?;
            let snapshot = SourceSnapshot::capture(&path, cancel)
                .map_err(|_| "Source is unavailable or could not be verified.")?;
            let identity = serde_json::to_value(&snapshot.identity)
                .map_err(|_| "Source identity is unavailable.")?;
            if raw.get("identity") != Some(&identity) {
                return Err("File changed since the queue was saved; add it manually.");
            }
            if raw
                .get("reviewedSourceIdentity")
                .is_some_and(|reviewed| reviewed != &identity)
            {
                return Err("Reviewed source changed; review it again.");
            }
            snapshot
                .assert_unchanged(cancel)
                .map_err(|_| "Source changed during queue loading.")?;
            Ok(SourceFile {
                path: path.clone(),
                size: snapshot.identity.size,
                relative_directory: PathBuf::from(entry.relative_directory),
            })
        };
        match evaluate() {
            Ok(source) => {
                let mut choices = serde_json::Map::new();
                for key in [
                    "colorInterpretation",
                    "encodingOverrides",
                    "exrSelection",
                    "reviewedSourceIdentity",
                    "iffAlpha",
                ] {
                    if let Some(value) = raw.get(key) {
                        choices.insert(key.into(), value.clone());
                    }
                }
                result.accepted.push(Accepted {
                    path: path.clone(),
                    choices: Value::Object(choices),
                });
                result.discovery.files.push(source);
            }
            Err(message) => result.discovery.errors.push(IntakeError {
                path,
                message: message.into(),
            }),
        }
    }
    Ok(result)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn matching_source_keeps_choices_and_changed_source_is_rejected() {
        let root = std::env::temp_dir().join(format!("jxl-queue-import-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("image.exr");
        std::fs::write(&path, b"original").unwrap();
        let cancel = AtomicBool::new(false);
        let identity = SourceSnapshot::capture(&path, &cancel).unwrap().identity;
        let bytes = serde_json::to_vec(&serde_json::json!({"version":3,"settings":crate::settings::Settings::defaults("encoder",4),"files":[{"path":path.to_str().unwrap(),"relativeDirectory":"nested","identity":identity,"colorInterpretation":"linear-srgb","encodingOverrides":{"effort":5},"exrSelection":{"layer":"beauty"}}]})).unwrap();
        let result = assess(&bytes, &cancel).unwrap();
        assert_eq!(result.discovery.files.len(), 1);
        assert_eq!(
            result.discovery.files[0].relative_directory,
            PathBuf::from("nested")
        );
        assert_eq!(
            result.accepted[0].choices["exrSelection"]["layer"],
            "beauty"
        );
        std::fs::write(&path, b"changed").unwrap();
        let result = assess(&bytes, &cancel).unwrap();
        assert!(result.discovery.files.is_empty());
        assert_eq!(result.discovery.errors.len(), 1);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
