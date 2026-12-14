//! Session-only native-picker grants for custom encoders. No IPC here.
//! A grant pins the selected executable and its parent chain until every
//! borrower releases it; a persisted path alone never recreates a grant.
#[cfg(windows)]
use crate::source_identity::{ReadPin, SourceSnapshot};
#[cfg(windows)]
use std::sync::atomic::AtomicBool;
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
const MAX_EXE_BYTES: u64 = 512 * 1024 * 1024;
pub struct EncoderGrant {
    path: PathBuf,
    #[cfg(windows)]
    _snapshot: SourceSnapshot,
    #[cfg(windows)]
    pin: ReadPin,
}
impl EncoderGrant {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn check(&self) -> io::Result<()> {
        #[cfg(windows)]
        {
            return self.pin.assert_unchanged(&AtomicBool::new(false));
        }
        #[cfg(not(windows))]
        {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Custom encoders require Windows.",
            ))
        }
    }
}
#[derive(Default, Clone)]
pub struct EncoderGrants(Arc<Mutex<Option<Arc<EncoderGrant>>>>);
impl EncoderGrants {
    /// `selected` must come directly from the native picker, never renderer IPC.
    pub fn authorize_selected(&self, selected: &Path) -> io::Result<Arc<EncoderGrant>> {
        #[cfg(not(windows))]
        {
            let _ = selected;
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Custom encoders require Windows.",
            ));
        }
        #[cfg(windows)]
        {
            if !selected.is_absolute()
                || !selected
                    .extension()
                    .and_then(|v| v.to_str())
                    .is_some_and(|v| v.eq_ignore_ascii_case("exe"))
                || std::fs::metadata(selected)?.len() > MAX_EXE_BYTES
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Select a local encoder executable.",
                ));
            }
            let cancel = AtomicBool::new(false);
            let snapshot = SourceSnapshot::capture(selected, &cancel)?;
            if snapshot.identity.size == 0 || snapshot.identity.size > MAX_EXE_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid encoder size",
                ));
            }
            let pin = snapshot.pin_read_only(&cancel)?;
            let grant = Arc::new(EncoderGrant {
                path: snapshot.path().to_owned(),
                _snapshot: snapshot,
                pin,
            });
            *self
                .0
                .lock()
                .map_err(|_| io::Error::other("Encoder authorization unavailable"))? =
                Some(grant.clone());
            Ok(grant)
        }
    }
    pub fn resolve(&self, configured: &Path) -> io::Result<Arc<EncoderGrant>> {
        let grant = self
            .0
            .lock()
            .map_err(|_| io::Error::other("Encoder authorization unavailable"))?
            .clone()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Select the custom encoder again to authorize it.",
                )
            })?;
        if configured != grant.path() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Select the configured custom encoder again to authorize it.",
            ));
        }
        grant.check()?;
        Ok(grant)
    }
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn selected_encoder_stays_pinned_while_executing_and_restart_requires_reselection() {
        let root = std::env::temp_dir().join(format!("jxl-encoder-grant-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/cjxl.exe");
        let path = root.join("custom.exe");
        std::fs::copy(&source, &path).unwrap();
        let grants = EncoderGrants::default();
        let grant = grants.authorize_selected(&path).unwrap();
        assert!(grants.resolve(&path).is_ok());
        assert!(EncoderGrants::default().resolve(&path).is_err());
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        let result = crate::process_runner::run_tool(
            &path,
            &["--version".into()],
            &AtomicBool::new(false),
            std::time::Duration::from_secs(30),
        );
        assert!(
            result.is_ok(),
            "selected encoder must run while its identity is pinned: {result:?}"
        );
        grant.check().unwrap();
        let second = root.join("second.exe");
        std::fs::copy(source, &second).unwrap();
        let replacement = grants.authorize_selected(&second).unwrap();
        assert!(grants.resolve(&path).is_err());
        assert!(
            std::fs::OpenOptions::new().write(true).open(&path).is_err(),
            "an active batch must retain its old grant"
        );
        drop(grant);
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_ok());
        drop(replacement);
        drop(grants);
        std::fs::remove_dir_all(root).unwrap();
    }
}
