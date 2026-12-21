//! Explicit, read-only import of Electron's JSON settings.
//!
//! The caller must obtain the source path through a trusted selection flow.
//! Import returns an in-memory candidate only; persisting it requires a
//! separate, explicit user decision and the Tauri settings store's safeguards.
use crate::{output_commit::journal_io::LockedDirectory, settings::Settings};
use serde_json::{Map, Value};
use std::{
    io::{self, Read},
    path::{Component, Path},
};

const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
const REQUIRED_FIELDS: &[&str] = &[
    "cjxlPath",
    "preset",
    "distance",
    "effort",
    "maxJobs",
    "mathMode",
    "forceVardct",
    "progressive",
    "noise",
    "noiseIso",
    "jpegFallback",
    "appendNames",
    "outputMode",
    "outputDir",
    "subfolder",
    "existingAction",
    "theme",
];

/// The supplied file is never modified. A successful return is a validated
/// candidate, not an instruction to enable original-file actions.
pub fn import_electron_settings(path: &Path) -> io::Result<Settings> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(invalid(
            "Settings source must be an absolute, unambiguous path",
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Settings source has no parent"))?;
    // Locks each directory component against replacement and refuses reparse
    // points. The file handle denies concurrent writes and renames while read.
    let directory = LockedDirectory::open(parent)?;
    let file = directory.read_locked(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("Settings source must be a regular file"));
    }
    let mut data = Vec::new();
    file.take(MAX_SETTINGS_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_SETTINGS_BYTES {
        return Err(invalid("Settings file exceeds the import size limit"));
    }
    let value: Value =
        serde_json::from_slice(&data).map_err(|_| invalid("Invalid settings JSON"))?;
    migrate_electron_settings(value).map_err(|e| invalid(&e))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(crate) fn migrate_electron_settings(value: Value) -> Result<Settings, String> {
    let mut input = match value {
        Value::Object(object) => object,
        _ => return Err("Settings must be an object".into()),
    };
    let default_value =
        serde_json::to_value(Settings::defaults("", 4)).map_err(|e| e.to_string())?;
    let mut defaults = default_value
        .as_object()
        .ok_or("Invalid built-in defaults")?
        .clone();
    // Electron's settings schema fills these legacy omissions differently from
    // the defaults for a newly created batch. Keep originals if no action was saved.
    defaults.insert("originalAction".into(), Value::String("keep".into()));
    defaults.insert("compareNearLossless".into(), Value::Bool(false));
    defaults.insert("compareJpegTranscode".into(), Value::Bool(false));
    defaults.insert(
        "protectedOriginalAction".into(),
        Value::String("move".into()),
    );
    if input.keys().any(|key| !defaults.contains_key(key)) {
        return Err("Settings contain unknown fields".into());
    }
    if REQUIRED_FIELDS.iter().any(|key| !input.contains_key(*key)) {
        return Err("Settings are missing required fields".into());
    }

    if !input.contains_key("protectedOriginalDestination") {
        let in_place = input.get("originalAction").and_then(Value::as_str) == Some("recycle")
            && input.get("protectedOriginalAction").and_then(Value::as_str) == Some("archive");
        input.insert(
            "protectedOriginalDestination".into(),
            Value::String(if in_place { "input" } else { "configured" }.into()),
        );
    }
    if let Some(Value::String(preset)) = input.get("preset") {
        if preset == "hdr-lossless" || preset == "hdr-balanced" {
            let is_lossless = preset == "hdr-lossless"
                && input.get("distance").and_then(Value::as_f64) == Some(0.0)
                && input.get("effort").and_then(Value::as_i64) == Some(7)
                && input.get("mathMode").and_then(Value::as_str) == Some("modular")
                && input.get("forceVardct").and_then(Value::as_bool) == Some(false)
                && input.get("noise").and_then(Value::as_bool) == Some(false);
            input.insert(
                "preset".into(),
                Value::String(if is_lossless { "lossless" } else { "custom" }.into()),
            );
        }
    }
    if input.get("folderDefaultsVersion").and_then(Value::as_u64) != Some(1) {
        replace_old_name(
            &mut input,
            "subfolder",
            &["_JXL_Output", "_JXLBC_Out", "jxl_output"],
            "_JXLBC_Output",
        );
        replace_old_name(
            &mut input,
            "originalSubfolder",
            &["_Originals"],
            "_JXLBC_Originals",
        );
        replace_old_name(
            &mut input,
            "protectedCustomSubfolder",
            &["_Originals"],
            "_JXLBC_Originals",
        );
        input.insert("folderDefaultsVersion".into(), 1.into());
    }
    defaults.extend(input);
    Settings::parse(Value::Object(defaults))
}

fn replace_old_name(input: &mut Map<String, Value>, key: &str, old: &[&str], replacement: &str) {
    if input
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|s| old.contains(&s))
    {
        input.insert(key.into(), Value::String(replacement.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, path::PathBuf};

    fn dir() -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("jxl-settings-import-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        path
    }
    fn current() -> Value {
        serde_json::to_value(Settings::defaults("encoder.exe", 4)).unwrap()
    }
    fn value(settings: Settings) -> Value {
        serde_json::to_value(settings).unwrap()
    }

    #[test]
    fn current_settings_are_imported_without_changing_source() {
        let dir = dir();
        let path = dir.join("settings.json");
        let bytes = serde_json::to_vec_pretty(&current()).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert_eq!(value(import_electron_settings(&path).unwrap()), current());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn migrates_old_folder_defaults_and_preserves_custom_names() {
        let mut old = current();
        let object = old.as_object_mut().unwrap();
        object.remove("folderDefaultsVersion");
        object.insert("subfolder".into(), json!("jxl_output"));
        object.insert("originalSubfolder".into(), json!("_Originals"));
        object.insert("protectedCustomSubfolder".into(), json!("My originals"));
        object.remove("protectedOriginalDestination");
        object.insert("originalAction".into(), json!("recycle"));
        object.insert("protectedOriginalAction".into(), json!("archive"));
        let migrated = value(migrate_electron_settings(old).unwrap());
        assert_eq!(migrated["subfolder"], "_JXLBC_Output");
        assert_eq!(migrated["originalSubfolder"], "_JXLBC_Originals");
        assert_eq!(migrated["protectedCustomSubfolder"], "My originals");
        assert_eq!(migrated["protectedOriginalDestination"], "input");
    }

    #[test]
    fn old_missing_action_defaults_are_conservative() {
        let mut old = current();
        let object = old.as_object_mut().unwrap();
        object.remove("originalAction");
        object.remove("protectedOriginalAction");
        object.remove("protectedOriginalDestination");
        let migrated = value(migrate_electron_settings(old).unwrap());
        assert_eq!(migrated["originalAction"], "keep");
        assert_eq!(migrated["protectedOriginalAction"], "move");
        assert_eq!(migrated["protectedOriginalDestination"], "configured");
    }

    #[test]
    fn retired_presets_preserve_settings() {
        let mut old = current();
        old["preset"] = json!("hdr-lossless");
        old["distance"] = json!(0);
        old["mathMode"] = json!("modular");
        old["forceVardct"] = json!(false);
        let result = value(migrate_electron_settings(old.clone()).unwrap());
        assert_eq!(result["preset"], "lossless");
        old["effort"] = json!(8);
        let result = value(migrate_electron_settings(old).unwrap());
        assert_eq!(result["preset"], "custom");
        assert_eq!(result["effort"], 8);
    }

    #[test]
    fn rejects_unknown_missing_and_invalid_fields() {
        let mut old = current();
        old["unexpected"] = json!(true);
        assert!(migrate_electron_settings(old).is_err());
        let mut missing = current();
        missing.as_object_mut().unwrap().remove("distance");
        assert!(migrate_electron_settings(missing).is_err());
        let mut invalid = current();
        invalid["originalAction"] = json!("surprise");
        assert!(migrate_electron_settings(invalid).is_err());
    }

    #[test]
    fn malformed_and_oversized_files_are_preserved() {
        let dir = dir();
        let path = dir.join("settings.json");
        for bytes in [
            b"not json".to_vec(),
            vec![b' '; MAX_SETTINGS_BYTES as usize + 1],
        ] {
            fs::write(&path, &bytes).unwrap();
            assert!(import_electron_settings(&path).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn relative_paths_are_rejected_without_access() {
        let error = import_electron_settings(Path::new("settings.json")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
    #[cfg(windows)]
    #[test]
    fn sharing_lock_fails_closed_and_preserves_original() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = dir();
        let path = dir.join("settings.json");
        let bytes = serde_json::to_vec(&current()).unwrap();
        fs::write(&path, &bytes).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(import_electron_settings(&path).is_err());
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::remove_dir_all(dir).unwrap();
    }
}
