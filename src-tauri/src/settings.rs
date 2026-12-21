//! Validated settings and conservative, atomic local persistence.
//!
//! This module does not choose an application-data directory or import the
//! Electron application's settings. The caller must supply a Tauri-owned path.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Settings(Map<String, Value>);

impl Settings {
    pub(crate) fn encoder_path(&self) -> &str {
        self.0["cjxlPath"].as_str().expect("validated encoder path")
    }

    pub(crate) fn with_encoder_path(mut self, path: &str) -> Self {
        self.0.insert("cjxlPath".into(), path.into());
        self
    }

    pub fn defaults(encoder: &str, logical_threads: usize) -> Self {
        let mut value: Value = serde_json::from_str(r#"{
            "zoomPercent":100,"logPanelWidth":400,"fileQueueHeight":220,"fileQueueWidth":360,"recoveryHistoryHeight":200,
            "cjxlPath":"","preset":"default","outputBitDepth":"auto","exrAssumeSrgb":true,
            "assumeUntaggedSrgb":true,"iffColor":"srgb","distance":1,"showQuality":false,
            "effort":7,"maxJobs":2,"encoderThreads":"auto",
            "manualEncoderThreads":2,"encoderTimeoutMinutes":120,"minFreeDiskMiB":256,
            "minFreeMemoryMiB":512,"estimatedJobMemoryMiB":512,"mathMode":"vardct",
            "forceVardct":true,"progressive":false,"fasterDecoding":0,"alphaDistance":0,
            "keepInvisible":true,"groupOrder":"auto","buffering":"auto","noise":false,"noiseIso":100,
            "jpegFallback":true,"compareNearLossless":true,"compareJpegTranscode":true,"compareLosslessThresholdPercent":1,"appendNames":true,"filenameHdr":true,"filenameMode":true,"filenameBitDepth":true,"filenameColor":true,"filenameProgressive":true,"filenameNoise":true,"stripFilenameBrackets":true,"outputPrefix":"","outputSuffix":"",
            "copyOutputCreationTime":true,"copyOutputModifiedTime":true,"originalPrefix":"",
            "originalSuffix":"","originalAction":"move","originalSubfolder":"_JXLBC_Originals",
            "protectOriginals":true,"allowAssumedSrgbOriginalActions":false,"protectedOriginalAction":"move","protectedUseConfiguredSubfolder":true,
            "protectedOriginalDestination":"configured","protectedCustomSubfolder":"_JXLBC_Originals",
            "archivePreset":"ultra","archiveThreads":2,"archiveThumbnail":true,"keepOriginalIfNotSmaller":true,
            "outputMode":"subfolder","outputDir":"","subfolder":"_JXLBC_Output","folderDefaultsVersion":1,
            "existingAction":"rename-new","theme":"dark","density":"comfortable","fontScalePercent":100,"reduceMotion":false
        }"#).expect("valid built-in defaults");
        value["cjxlPath"] = encoder.into();
        value["maxJobs"] = ((logical_threads.max(1) / 2).clamp(1, 8)).into();
        Self(value.as_object_mut().unwrap().clone())
    }

    /// Accept only the complete current schema. Older settings require an explicit
    /// migration; missing fields never silently acquire potentially unsafe defaults.
    pub fn parse(mut value: Value) -> Result<Self, String> {
        // Existing installations must explicitly opt into actions on untagged images.
        if let Some(object) = value.as_object_mut() {
            object.entry("allowAssumedSrgbOriginalActions").or_insert(Value::Bool(false));
            object
                .entry("density")
                .or_insert(Value::String("comfortable".into()));
            object.entry("fontScalePercent").or_insert(Value::from(100));
            object.entry("reduceMotion").or_insert(Value::Bool(false));
            object.entry("recoveryHistoryHeight").or_insert(Value::from(200));
            // The former option was enabled by default but only affected one preset.
            // Expanding it to every lossy conversion requires a new opt-in.
            if !object.contains_key("compareLosslessThresholdPercent") {
                object.insert("compareNearLossless".into(), Value::Bool(false));
                object.insert("compareLosslessThresholdPercent".into(), Value::from(1));
            }
            object.entry("compareJpegTranscode").or_insert(Value::Bool(false));
            object.entry("compareNearLossless").or_insert(Value::Bool(false));
            for key in ["filenameHdr", "filenameMode", "filenameBitDepth", "filenameColor", "filenameProgressive", "filenameNoise", "stripFilenameBrackets"] {
                object.entry(key).or_insert(Value::Bool(true));
            }
        }
        if let Some(object) = value.as_object_mut() {
            if object.get("preset").and_then(Value::as_str) == Some("screenshot") {
                let is_lossless = object.get("distance").and_then(Value::as_f64) == Some(0.0)
                    && object.get("effort").and_then(Value::as_u64) == Some(7)
                    && object.get("mathMode").and_then(Value::as_str) == Some("modular")
                    && object.get("noise").and_then(Value::as_bool) == Some(false);
                object.insert("preset".into(), Value::String(if is_lossless { "lossless" } else { "custom" }.into()));
            }
        }
        let object = value.as_object().ok_or("Settings must be an object")?;
        let defaults = Self::defaults("", 4);
        if object.len() != defaults.0.len() || object.keys().any(|k| !defaults.0.contains_key(k)) {
            return Err("Settings contain missing or unknown fields".into());
        }
        for (key, default) in &defaults.0 {
            let v = &object[key];
            if default.is_boolean() && !v.is_boolean() {
                return Err(format!("Invalid {key}"));
            }
        }
        for (key, min, max) in [
            ("zoomPercent", 50, 200),
            ("fontScalePercent", 100, 130),
            ("logPanelWidth", 100, 10000),
            ("fileQueueHeight", 140, 10000),
            ("fileQueueWidth", 100, 10000),
            ("recoveryHistoryHeight", 96, 10000),
            ("effort", 1, 11),
            ("compareLosslessThresholdPercent", 0, 10),
            ("maxJobs", 1, 32),
            ("manualEncoderThreads", 0, 64),
            ("encoderTimeoutMinutes", 1, 1440),
            ("minFreeDiskMiB", 64, 1048576),
            ("minFreeMemoryMiB", 128, 1048576),
            ("estimatedJobMemoryMiB", 128, 1048576),
            ("fasterDecoding", 0, 4),
            ("archiveThreads", 1, 16),
            ("folderDefaultsVersion", 1, 1),
        ] {
            if !object[key]
                .as_i64()
                .is_some_and(|x| (min..=max).contains(&x))
            {
                return Err(format!("Invalid {key}"));
            }
        }
        for (key, max) in [
            ("distance", 25.0),
            ("alphaDistance", 25.0),
            ("noiseIso", 100000.0),
        ] {
            if !object[key]
                .as_f64()
                .is_some_and(|x| x.is_finite() && x >= 0.0 && x <= max)
            {
                return Err(format!("Invalid {key}"));
            }
        }
        for (key, choices) in [
            (
                "preset",
                &[
                    "default",
                    "middle",
                    "lossless",
                    "near-lossless",
                    "custom",
                ][..],
            ),
            ("iffColor", &["unknown", "srgb", "linear-srgb", "acescg"]),
            ("mathMode", &["vardct", "modular"]),
            ("groupOrder", &["auto", "scanline", "center"]),
            ("buffering", &["auto", "full", "streaming"]),
            ("originalAction", &["keep", "recycle", "move", "delete"]),
            ("protectedOriginalAction", &["keep", "move", "archive"]),
            (
                "protectedOriginalDestination",
                &["configured", "custom", "input"],
            ),
            (
                "archivePreset",
                &["store", "fastest", "fast", "normal", "maximum", "ultra"],
            ),
            ("outputMode", &["original", "specific", "subfolder"]),
            (
                "existingAction",
                &["skip", "overwrite", "rename-old", "rename-new"],
            ),
            ("theme", &["dark", "light", "system"]),
            ("density", &["compact", "comfortable", "spacious"]),
        ] {
            if !object[key].as_str().is_some_and(|s| choices.contains(&s)) {
                return Err(format!("Invalid {key}"));
            }
        }
        if object["outputBitDepth"] != "auto"
            && !object["outputBitDepth"]
                .as_u64()
                .is_some_and(|n| [8, 10, 12, 16].contains(&n))
        {
            return Err("Invalid outputBitDepth".into());
        }
        if object["encoderThreads"] != "auto"
            && !object["encoderThreads"].as_u64().is_some_and(|n| n <= 64)
        {
            return Err("Invalid encoderThreads".into());
        }
        for key in ["cjxlPath", "outputDir"] {
            if !object[key]
                .as_str()
                .is_some_and(|s| s.encode_utf16().count() <= 32767)
            {
                return Err(format!("Invalid {key}"));
            }
        }
        for key in [
            "outputPrefix",
            "outputSuffix",
            "originalPrefix",
            "originalSuffix",
        ] {
            if !object[key]
                .as_str()
                .is_some_and(|s| valid_component(s, true))
            {
                return Err(format!("Invalid {key}"));
            }
        }
        for key in ["subfolder", "originalSubfolder", "protectedCustomSubfolder"] {
            if !object[key]
                .as_str()
                .is_some_and(|s| valid_component(s, false))
            {
                return Err(format!("Invalid {key}"));
            }
        }
        Ok(Self(object.clone()))
    }
}

fn valid_component(s: &str, suffix: bool) -> bool {
    if s.encode_utf16().count() > 100
        || s.chars()
            .any(|c| c <= '\u{1f}' || "<>:\"/\\|?*".contains(c))
    {
        return false;
    }
    if suffix {
        return true;
    }
    if s.is_empty() || s.ends_with(['.', ' ']) {
        return false;
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_lowercase();
    if matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") {
        return false;
    }
    if stem.len() == 4
        && (stem.starts_with("com") || stem.starts_with("lpt"))
        && matches!(stem.as_bytes()[3], b'1'..=b'9')
    {
        return false;
    }
    true
}

impl<'de> Deserialize<'de> for Settings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

/// This store uses a distinct filename inside Tauri-owned application data.
/// It never opens or modifies Electron's settings automatically.
pub struct SettingsStore {
    path: PathBuf,
    writer: Mutex<()>,
}
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
const LOCK_TIMEOUT: Duration = Duration::from_secs(2);
impl SettingsStore {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            path: directory.join("tauri-settings-v1.json"),
            writer: Mutex::new(()),
        }
    }
    pub fn load(&self) -> io::Result<Option<Settings>> {
        let parent = self.path.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "missing settings directory")
        })?;
        let directory = match crate::output_commit::journal_io::LockedDirectory::open(parent) {
            Ok(directory) => directory,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        match directory.read_locked(&self.path) {
            Ok(file) => {
                let mut bytes = Vec::new();
                file.take(MAX_SETTINGS_BYTES + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_SETTINGS_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Settings file is too large",
                    ));
                }
                serde_json::from_slice(&bytes)
                    .map(Some)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// Create settings only when no destination exists. The process lock also
    /// serializes this operation with normal settings writes.
    pub fn save_new(&self, settings: &Settings) -> io::Result<()> {
        let _guard = self
            .writer
            .lock()
            .map_err(|_| io::Error::other("settings lock poisoned"))?;
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "missing settings directory")
            })?;
        let _directory = lock_or_create_settings_directory(parent)?;
        let _process_lock = ProcessLock::acquire(parent)?;
        crate::settings_import_store::create_new(parent, settings)
    }
    pub fn save(&self, settings: &Settings) -> io::Result<()> {
        let _guard = self
            .writer
            .lock()
            .map_err(|_| io::Error::other("settings lock poisoned"))?;
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "missing settings directory")
            })?;
        let _directory = lock_or_create_settings_directory(parent)?;
        let _process_lock = ProcessLock::acquire(parent)?;
        retry_locked(|| crate::settings_replace_store::replace(parent, settings))
    }
}

fn lock_or_create_settings_directory(
    parent: &Path,
) -> io::Result<crate::output_commit::journal_io::LockedDirectory> {
    use crate::output_commit::journal_io::LockedDirectory;
    match LockedDirectory::open(parent) {
        Ok(directory) => Ok(directory),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let ancestor = parent.parent().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "missing app-data ancestor")
            })?;
            let _ancestor = LockedDirectory::open(ancestor)?;
            match fs::create_dir(parent) {
                Ok(()) => (),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                Err(error) => return Err(error),
            }
            LockedDirectory::open(parent)
        }
        Err(error) => Err(error),
    }
}

/// Reject existing reparse points in the path, including parent directories.
/// This is defense in depth, not a substitute for handle-relative directory APIs.
fn check_ancestors(path: &Path) -> io::Result<()> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "settings path must be absolute",
        ));
    }
    let mut current = PathBuf::new();
    for component in path.components() {
        if matches!(component, std::path::Component::ParentDir) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "parent traversal is not allowed",
            ));
        }
        current.push(component.as_os_str());
        // A Windows drive prefix alone resolves relative to its working directory.
        if matches!(component, std::path::Component::Prefix(_)) {
            continue;
        }
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "reparse paths are not allowed",
                        ));
                    }
                }
                if metadata.file_type().is_symlink() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "symbolic links are not allowed",
                    ));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn is_transient(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(5 | 32 | 33))
    }
    #[cfg(not(windows))]
    {
        matches!(
            error.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::AlreadyExists
        )
    }
}

fn retry_locked<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let deadline = Instant::now() + LOCK_TIMEOUT;
    loop {
        match operation() {
            Err(error) if is_transient(&error) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50))
            }
            result => return result,
        }
    }
}

struct ProcessLock {
    _file: std::fs::File,
    #[cfg(not(windows))]
    path: PathBuf,
}
impl ProcessLock {
    fn acquire(directory: &Path) -> io::Result<Self> {
        let path = directory.join("tauri-settings-v1.lock");
        retry_locked(|| check_ancestors(&path))?;
        let file = retry_locked(|| {
            let mut options = OpenOptions::new();
            options.read(true).write(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
                options
                    .create(true)
                    .share_mode(0)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
            }
            #[cfg(not(windows))]
            {
                options.create_new(true);
            }
            let file = options.open(&path)?;
            let metadata = file.metadata()?;
            if !metadata.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid settings lock",
                ));
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "invalid settings lock",
                    ));
                }
            }
            Ok(file)
        })?;
        Ok(Self {
            _file: file,
            #[cfg(not(windows))]
            path,
        })
    }
}
#[cfg(not(windows))]
impl Drop for ProcessLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!("jxl-settings-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        path
    }
    #[test]
    fn defaults_match_and_recommended_jobs_are_bounded() {
        let settings = Settings::defaults("cjxl.exe", 16);
        assert_eq!(settings.0["maxJobs"], 8);
        assert_eq!(settings.0["effort"], 7);
        assert_eq!(settings.0["originalAction"], "move");
        assert_eq!(settings.0["protectedOriginalAction"], "move");
        assert_eq!(settings.0["compareNearLossless"], true);
        assert_eq!(settings.0["compareJpegTranscode"], true);
        assert!(Settings::parse(serde_json::to_value(settings).unwrap()).is_ok());
        assert_eq!(Settings::defaults("", 1).0["maxJobs"], 1);
    }
    #[test]
    fn queue_width_accepts_the_new_minimum() {
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        value["fileQueueWidth"] = json!(100);
        assert_eq!(Settings::parse(value.clone()).unwrap().0["fileQueueWidth"], 100);
        value["fileQueueWidth"] = json!(99);
        assert!(Settings::parse(value).is_err());
    }
    #[test]
    fn log_width_accepts_the_new_minimum() {
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        value["logPanelWidth"] = json!(100);
        assert_eq!(Settings::parse(value.clone()).unwrap().0["logPanelWidth"], 100);
        value["logPanelWidth"] = json!(99);
        assert!(Settings::parse(value).is_err());
    }
    #[test]
    fn recovery_panel_height_migrates_and_is_validated() {
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        value.as_object_mut().unwrap().remove("recoveryHistoryHeight");
        assert_eq!(Settings::parse(value.clone()).unwrap().0["recoveryHistoryHeight"], 200);
        value["recoveryHistoryHeight"] = json!(245);
        assert_eq!(Settings::parse(value.clone()).unwrap().0["recoveryHistoryHeight"], 245);
        value["recoveryHistoryHeight"] = json!(95);
        assert!(Settings::parse(value).is_err());
    }
    #[test]
    fn comparison_defaults_on_and_validates_the_percentage() {
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        assert_eq!(value["compareNearLossless"], true);
        assert_eq!(value["compareLosslessThresholdPercent"], 1);
        value["compareNearLossless"] = json!(true);
        value.as_object_mut().unwrap().remove("compareLosslessThresholdPercent");
        let old = Settings::parse(value.clone()).unwrap();
        assert_eq!(old.0["compareNearLossless"], false);
        assert_eq!(old.0["compareLosslessThresholdPercent"], 1);
        for threshold in [json!(0), json!(1), json!(10)] {
            value["compareLosslessThresholdPercent"] = threshold;
            assert_eq!(Settings::parse(value.clone()).unwrap().0["compareNearLossless"], true);
        }
        for invalid in [json!(-1), json!(11), json!(1.5), json!("1")] {
            value["compareLosslessThresholdPercent"] = invalid;
            assert!(Settings::parse(value.clone()).is_err());
        }
    }
    #[test]
    fn untagged_original_actions_require_a_boolean_opt_in() {
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        let key = "allowAssumedSrgbOriginalActions";
        assert_eq!(value[key], false);
        value.as_object_mut().unwrap().remove(key);
        assert_eq!(Settings::parse(value.clone()).unwrap().0[key], false);
        value[key] = json!("true");
        assert!(Settings::parse(value.clone()).is_err());
        value[key] = json!(true);
        assert_eq!(Settings::parse(value).unwrap().0[key], true);
    }
    #[test]
    fn jpeg_comparison_is_independent_and_opt_in() {
        let mut raw = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        assert_eq!(raw.as_object_mut().unwrap().remove("compareJpegTranscode"), Some(json!(true)));
        assert_eq!(Settings::parse(raw.clone()).unwrap().0["compareJpegTranscode"], false);
        raw["compareJpegTranscode"] = json!(true);
        let parsed = Settings::parse(raw.clone()).unwrap();
        assert_eq!(parsed.0["compareNearLossless"], true);
        assert_eq!(parsed.0["compareJpegTranscode"], true);
        raw["compareJpegTranscode"] = json!(1);
        assert!(Settings::parse(raw).is_err());
    }

    #[test]
    fn old_settings_gain_filename_preferences_without_resetting_other_fields() {
        let mut value = serde_json::to_value(Settings::defaults("cjxl.exe", 4)).unwrap();
        value["distance"] = serde_json::json!(1.5);
        for key in ["filenameHdr", "filenameMode", "filenameBitDepth", "filenameColor", "filenameProgressive", "filenameNoise", "stripFilenameBrackets", "compareNearLossless"] {
            value.as_object_mut().unwrap().remove(key);
        }
        let result = serde_json::to_value(Settings::parse(value).unwrap()).unwrap();
        assert_eq!(result["distance"], 1.5);
        assert_eq!(result["filenameColor"], true);
    }
    #[test]
    fn density_defaults_for_old_settings_and_validates_choices() {
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        value["distance"] = json!(1.5);
        value.as_object_mut().unwrap().remove("density");
        let parsed = serde_json::to_value(Settings::parse(value.clone()).unwrap()).unwrap();
        assert_eq!(parsed["density"], "comfortable");
        assert_eq!(parsed["distance"], 1.5);
        for density in ["compact", "comfortable", "spacious"] {
            value["density"] = json!(density);
            assert_eq!(
                serde_json::to_value(Settings::parse(value.clone()).unwrap()).unwrap()["density"],
                density
            );
        }
        value["density"] = json!("invalid");
        assert!(Settings::parse(value).is_err());
    }
    #[test]
    fn appearance_preferences_migrate_and_validate() {
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        value.as_object_mut().unwrap().remove("fontScalePercent");
        value.as_object_mut().unwrap().remove("reduceMotion");
        let parsed = serde_json::to_value(Settings::parse(value.clone()).unwrap()).unwrap();
        assert_eq!(parsed["fontScalePercent"], 100);
        assert_eq!(parsed["reduceMotion"], false);
        value["fontScalePercent"] = json!(120);
        value["reduceMotion"] = json!(true);
        assert!(Settings::parse(value.clone()).is_ok());
        value["fontScalePercent"] = json!(99);
        assert!(Settings::parse(value.clone()).is_err());
        value["fontScalePercent"] = json!(131);
        assert!(Settings::parse(value).is_err());
    }
    #[test]
    fn retired_screenshot_preset_keeps_saved_encoding_settings() {
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        value["preset"] = serde_json::json!("screenshot");
        value["distance"] = serde_json::json!(0);
        value["mathMode"] = serde_json::json!("modular");
        let parsed = serde_json::to_value(Settings::parse(value.clone()).unwrap()).unwrap();
        assert_eq!(parsed["preset"], "lossless");
        value["effort"] = serde_json::json!(5);
        let parsed = serde_json::to_value(Settings::parse(value).unwrap()).unwrap();
        assert_eq!(parsed["preset"], "custom");
        assert_eq!(parsed["effort"], 5);
    }
    #[test]
    fn rejects_unknown_invalid_and_reserved_names() {
        let value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        for (key, invalid) in [
            ("subfolder", json!("CON.txt")),
            ("effort", json!(12)),
            ("distance", json!(-1)),
            ("originalSuffix", json!("/bad")),
            ("encoderThreads", json!(65)),
        ] {
            let mut altered = value.clone();
            altered[key] = invalid;
            assert!(Settings::parse(altered).is_err(), "{key}");
        }
        let mut altered = value;
        altered["extra"] = json!(true);
        assert!(Settings::parse(altered).is_err());
    }
    #[test]
    fn direct_store_load_rejects_oversized_data() {
        let dir = dir();
        let path = dir.join("tauri-settings-v1.json");
        fs::write(&path, vec![b' '; MAX_SETTINGS_BYTES as usize + 1]).unwrap();
        assert_eq!(
            SettingsStore::new(dir.clone()).load().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(fs::metadata(path).unwrap().len(), MAX_SETTINGS_BYTES + 1);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn round_trip_and_replacement() {
        let dir = dir();
        let store = SettingsStore::new(dir.clone());
        assert!(store.load().unwrap().is_none());
        let a = Settings::defaults("a", 4);
        store.save(&a).unwrap();
        assert_eq!(store.load().unwrap(), Some(a));
        let b = Settings::defaults("b", 16);
        store.save(&b).unwrap();
        assert_eq!(store.load().unwrap(), Some(b));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn creates_only_the_missing_application_directory_and_saves() {
        let root = dir();
        let app_data = root.join("app-data");
        let store = SettingsStore::new(app_data.clone());
        let expected = Settings::defaults("encoder", 4);
        store.save(&expected).unwrap();
        assert_eq!(store.load().unwrap(), Some(expected));
        assert!(app_data.join("tauri-settings-v1.json").is_file());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn invalid_existing_settings_are_preserved() {
        let dir = dir();
        let path = dir.join("tauri-settings-v1.json");
        fs::write(&path, b"invalid").unwrap();
        let store = SettingsStore::new(dir.clone());
        assert!(store.save(&Settings::defaults("", 4)).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"invalid");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn does_not_modify_electron_settings_file() {
        let dir = dir();
        let electron = dir.join("settings.json");
        fs::write(&electron, b"electron-settings").unwrap();
        SettingsStore::new(dir.clone())
            .save(&Settings::defaults("", 4))
            .unwrap();
        assert_eq!(fs::read(electron).unwrap(), b"electron-settings");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn locked_settings_are_preserved() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = dir();
        let store = SettingsStore::new(dir.clone());
        let original = Settings::defaults("first", 4);
        store.save(&original).unwrap();
        let locked = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(dir.join("tauri-settings-v1.json"))
            .unwrap();
        assert!(store.save(&Settings::defaults("second", 4)).is_err());
        drop(locked);
        assert_eq!(store.load().unwrap(), Some(original));
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn independent_stores_wait_for_cross_process_lock() {
        let dir = dir();
        let lock = ProcessLock::acquire(&dir).unwrap();
        let other = SettingsStore::new(dir.clone());
        let started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let started_in_thread = started.clone();
        let handle = std::thread::spawn(move || {
            started_in_thread.store(true, std::sync::atomic::Ordering::SeqCst);
            other.save(&Settings::defaults("test", 4))
        });
        while !started.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(150));
        assert!(!handle.is_finished());
        drop(lock);
        handle.join().unwrap().unwrap();
        assert!(SettingsStore::new(dir.clone()).load().unwrap().is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn cross_process_lock_child() {
        if let Some(directory) = std::env::var_os("JXL_SETTINGS_TEST_CHILD_DIRECTORY") {
            SettingsStore::new(PathBuf::from(directory))
                .save(&Settings::defaults("child", 4))
                .unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn distinct_process_waits_until_lock_released() {
        let dir = dir();
        let lock = ProcessLock::acquire(&dir).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "settings::tests::cross_process_lock_child"])
            .env("JXL_SETTINGS_TEST_CHILD_DIRECTORY", &dir)
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(child.try_wait().unwrap().is_none());
        drop(lock);
        assert!(child.wait().unwrap().success());
        assert_eq!(
            SettingsStore::new(dir.clone()).load().unwrap().unwrap().0["cjxlPath"],
            "child"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn reject_a_reparse_settings_path_when_symlinks_supported() {
        use std::os::windows::fs::symlink_file;
        let dir = dir();
        let other = dir.join("foreign-settings.json");
        fs::write(&other, b"untouched").unwrap();
        let link = dir.join("tauri-settings-v1.json");
        if symlink_file(&other, &link).is_ok() {
            let store = SettingsStore::new(dir.clone());
            assert!(store.load().is_err());
            assert!(store.save(&Settings::defaults("", 4)).is_err());
            assert_eq!(fs::read(other).unwrap(), b"untouched");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
