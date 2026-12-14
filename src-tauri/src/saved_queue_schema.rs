//! Strict, bounded parser for Electron saved-queue manifests. Parsing a queue
//! does not authorize conversion, mutation, or automatic resumption.
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::HashSet,
    path::{Component, Path},
};

const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_FILES: usize = 10_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Entry {
    pub path: String,
    pub relative_directory: String,
    pub identity: Option<QueueIdentity>,
    pub color_interpretation: Option<String>,
    pub encoding_overrides: Option<Overrides>,
    pub exr_selection: Option<Selection>,
    pub reviewed_source_identity: Option<QueueIdentity>,
    pub iff_alpha: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueIdentity {
    pub device: String,
    pub inode: String,
    pub size: u64,
    pub modified: String,
    pub changed: String,
    pub sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Overrides {
    pub distance: Option<f64>,
    pub effort: Option<u8>,
    pub output_bit_depth: Option<Value>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub layer: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Queue {
    version: u8,
    files: Vec<Entry>,
    settings: Value,
}
pub struct ParsedQueue {
    pub files: Vec<Entry>,
    pub settings: crate::settings::Settings,
    pub version: u8,
}

fn valid_identity(id: &QueueIdentity) -> bool {
    [&id.device, &id.inode, &id.modified, &id.changed]
        .iter()
        .all(|s| !s.is_empty() && s.len() <= 128)
        && id.size <= 9_007_199_254_740_991
        && id.sha256.len() == 64
        && id
            .sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn parse(bytes: &[u8]) -> Result<ParsedQueue, &'static str> {
    if bytes.len() > MAX_BYTES {
        return Err("Queue exceeds size limit.");
    }
    let queue: Queue = serde_json::from_slice(bytes).map_err(|_| "Invalid queue schema.")?;
    if !matches!(queue.version, 2 | 3) || queue.files.len() > MAX_FILES {
        return Err("Unsupported queue version or size.");
    }
    let settings = match crate::settings::Settings::parse(queue.settings.clone()) {
        Ok(settings) => settings,
        Err(_) => {
            // The migration helper understands Electron's omitted optional fields
            // and retired presets. An explicitly unknown version is ambiguous.
            if queue
                .settings
                .get("folderDefaultsVersion")
                .is_some_and(|v| v.as_u64() != Some(1))
            {
                return Err("Unsupported saved queue settings version.");
            }
            crate::settings_migration::migrate_electron_settings(queue.settings)
                .map_err(|_| "Unsupported or invalid queue settings.")?
        }
    };
    let mut paths = HashSet::new();
    for e in &queue.files {
        let path = Path::new(&e.path);
        if e.path.is_empty()
            || e.path.len() > 32767
            || !path.is_absolute()
            || e.path.contains('\0')
            || !paths.insert(e.path.to_lowercase())
        {
            return Err("Invalid or duplicate queue path.");
        }
        let relative = Path::new(&e.relative_directory);
        if e.relative_directory.len() > 32767
            || e.relative_directory.contains('\0')
            || relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err("Invalid relative directory.");
        }
        if (queue.version == 3 && e.identity.is_none())
            || e.identity.as_ref().is_some_and(|v| !valid_identity(v))
            || e.reviewed_source_identity
                .as_ref()
                .is_some_and(|v| !valid_identity(v))
        {
            return Err("Invalid source identity.");
        }
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if let Some(alpha) = &e.iff_alpha {
            if ext != "iff"
                || !matches!(alpha.as_str(), "straight" | "premultiplied")
                || e.reviewed_source_identity.is_none()
            {
                return Err("IFF alpha choice requires a reviewed IFF source identity.");
            }
        }
        if let Some(choice) = &e.color_interpretation {
            let ok = match ext.as_str() {
                "exr" => matches!(
                    choice.as_str(),
                    "require-metadata" | "linear-srgb" | "acescg" | "linear-rec2020" | "linear-p3"
                ),
                "iff" => matches!(
                    choice.as_str(),
                    "require-metadata" | "srgb" | "linear-srgb" | "acescg"
                ),
                _ => false,
            };
            if !ok {
                return Err("Invalid per-file color interpretation.");
            }
        }
        if let Some(o) = &e.encoding_overrides {
            if o.distance
                .is_some_and(|v| !v.is_finite() || !(0.0..=25.0).contains(&v))
                || o.effort.is_some_and(|v| !(1..=11).contains(&v))
                || o.output_bit_depth.as_ref().is_some_and(|v| {
                    v.as_str() != Some("auto")
                        && !v.as_u64().is_some_and(|n| matches!(n, 8 | 10 | 12 | 16))
                })
            {
                return Err("Invalid per-file encoding settings.");
            }
        }
        if let Some(s) = &e.exr_selection {
            if ext != "exr"
                || s.layer.len() > 250
                || !s
                    .layer
                    .bytes()
                    .all(|b| (0x20..=0x7e).contains(&b) && !b",{}=".contains(&b))
            {
                return Err("Invalid EXR channel selection.");
            }
        }
    }
    Ok(ParsedQueue {
        files: queue.files,
        settings,
        version: queue.version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn fixture() -> Value {
        json!({ "version": 3, "settings": crate::settings::Settings::defaults("encoder", 4), "files": [{
            "path": if cfg!(windows) { "C:\\fixtures\\source.exr" } else { "/fixtures/source.exr" },
            "relativeDirectory":"nested", "colorInterpretation":"linear-srgb", "encodingOverrides":{"distance":0.5,"effort":7,"outputBitDepth":16},
            "exrSelection":{"layer":"beauty"}, "identity":{"device":"1","inode":"2","size":1,"modified":"1","changed":"1","sha256":"a".repeat(64)}
        }] })
    }
    #[test]
    fn preserves_supported_per_file_choices() {
        let parsed = parse(&serde_json::to_vec(&fixture()).unwrap()).unwrap();
        assert_eq!(
            parsed.files[0].color_interpretation.as_deref(),
            Some("linear-srgb")
        );
        assert_eq!(
            parsed.files[0]
                .encoding_overrides
                .as_ref()
                .unwrap()
                .output_bit_depth,
            Some(json!(16))
        );
        assert_eq!(
            parsed.files[0].exr_selection.as_ref().unwrap().layer,
            "beauty"
        );
    }
    #[test]
    fn rejects_invalid_paths_choices_and_missing_identities() {
        let original = fixture();
        for (key, value) in [
            ("relativeDirectory", json!("../outside")),
            ("colorInterpretation", json!("srgb")),
            ("identity", Value::Null),
        ] {
            let mut invalid = original.clone();
            invalid["files"][0][key] = value;
            assert!(parse(&serde_json::to_vec(&invalid).unwrap()).is_err());
        }
        assert!(parse(&vec![0; MAX_BYTES + 1]).is_err());
    }

    // Mirrors the archived saved-queue tests' v3 EXR selection fixture with
    // settings predating the optional protected-original destination field.
    #[test]
    fn migrates_supported_electron_queue_settings_without_losing_choices() {
        let mut old = fixture();
        let settings = old["settings"].as_object_mut().unwrap();
        settings.remove("protectedOriginalDestination");
        settings.remove("folderDefaultsVersion");
        settings.remove("originalAction");
        settings.remove("protectedOriginalAction");
        settings.insert("subfolder".into(), json!("jxl_output"));
        settings.insert("preset".into(), json!("hdr-lossless"));
        settings.insert("distance".into(), json!(0));
        settings.insert("mathMode".into(), json!("modular"));
        settings.insert("forceVardct".into(), json!(false));
        let parsed = parse(&serde_json::to_vec(&old).unwrap()).unwrap();
        let settings = serde_json::to_value(parsed.settings).unwrap();
        assert_eq!(settings["preset"], "lossless");
        assert_eq!(settings["subfolder"], "_JXLBC_Output");
        assert_eq!(settings["originalAction"], "keep");
        assert_eq!(
            parsed.files[0].exr_selection.as_ref().unwrap().layer,
            "beauty"
        );
        assert_eq!(
            parsed.files[0].encoding_overrides.as_ref().unwrap().effort,
            Some(7)
        );
        assert_eq!(
            parsed.files[0].color_interpretation.as_deref(),
            Some("linear-srgb")
        );
    }

    #[test]
    fn legacy_settings_reject_unknown_versions_and_missing_required_values() {
        for key in ["future", "version", "missing"] {
            let mut old = fixture();
            match key {
                "future" => old["settings"]["futureSetting"] = json!(true),
                "version" => old["settings"]["folderDefaultsVersion"] = json!(2),
                _ => {
                    old["settings"].as_object_mut().unwrap().remove("distance");
                }
            }
            assert!(parse(&serde_json::to_vec(&old).unwrap()).is_err());
        }
    }
}
