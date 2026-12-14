//! Do not silently replace a configured encoder with a different executable.
use crate::encoder_grants::{EncoderGrant, EncoderGrants};
use crate::settings::Settings;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
pub const MISMATCH: &str = "The configured encoder is not the bundled encoder.";
pub fn require_bundled(settings: &Settings, bundled: &Path) -> Result<(), &'static str> {
    let value = serde_json::to_value(settings).map_err(|_| MISMATCH)?;
    let configured = value["cjxlPath"].as_str().ok_or(MISMATCH)?;
    let bundled = bundled.to_str().ok_or(MISMATCH)?;
    if configured.is_empty()
        || !Path::new(configured).is_absolute()
        || !Path::new(bundled).is_absolute()
    {
        return Err(MISMATCH);
    }
    #[cfg(windows)]
    let equal = {
        fn normalize(value: &str) -> String {
            let s = value.replace('/', "\\");
            s.strip_prefix(r"\\?\").unwrap_or(&s).to_lowercase()
        }
        normalize(configured) == normalize(bundled)
    };
    #[cfg(not(windows))]
    let equal = configured == bundled;
    if equal {
        Ok(())
    } else {
        Err(MISMATCH)
    }
}
/// Only a picker-issued live grant can authorize a non-bundled path.
pub fn resolve(
    settings: &Settings,
    bundled: &Path,
    grants: &EncoderGrants,
) -> Result<(PathBuf, Option<Arc<EncoderGrant>>), String> {
    if require_bundled(settings, bundled).is_ok() {
        return Ok((bundled.to_owned(), None));
    }
    let value = serde_json::to_value(settings).map_err(|_| "Invalid encoder settings.")?;
    let configured = value["cjxlPath"]
        .as_str()
        .ok_or("Invalid encoder settings.")?;
    let grant = grants.resolve(Path::new(configured)).map_err(|_| {
        "Select the custom encoder again to authorize it for this session.".to_owned()
    })?;
    Ok((grant.path().to_owned(), Some(grant)))
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_configured_bundled_path_and_rejects_legacy_custom_path() {
        let path = Path::new(r"C:\Program Files\App\cjxl.exe");
        let settings = Settings::defaults(r"c:/program files/app/cjxl.exe", 4);
        assert!(require_bundled(&settings, path).is_ok());
        assert!(require_bundled(
            &Settings::defaults(r"\\?\C:\Program Files\App\cjxl.exe", 4),
            path
        )
        .is_ok());
        assert!(require_bundled(&Settings::defaults(r"C:\Other\cjxl.exe", 4), path).is_err());
        assert!(require_bundled(&Settings::defaults("", 4), path).is_err());
        assert!(require_bundled(
            &Settings::defaults(r"C:\Program Files\App\..\Other\cjxl.exe", 4),
            path
        )
        .is_err());
    }
}
