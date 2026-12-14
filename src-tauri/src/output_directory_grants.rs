//! Native-picker output-directory grants. A renderer-supplied path is never
//! authority; the picked directory is reopened and identity-checked at use.
use crate::output_commit::journal_io::LockedDirectory;
use std::{
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};
#[derive(Default)]
pub struct OutputDirectoryGrants(Mutex<Option<(PathBuf, (String, String))>>);
impl OutputDirectoryGrants {
    /// Only trusted native picker code may call this method.
    pub(crate) fn grant_picked(&self, path: PathBuf) -> io::Result<()> {
        let guard = LockedDirectory::open(&path)?;
        let identity = guard.identity().clone();
        *self
            .0
            .lock()
            .map_err(|_| io::Error::other("Output grant unavailable"))? = Some((path, identity));
        Ok(())
    }
    /// Keep the exact directory pinned during native confirmation, then bind
    /// the grant to its unchanged identity. Declining preserves the old grant.
    pub(crate) fn grant_after_confirmation(
        &self,
        path: PathBuf,
        confirm: impl FnOnce(&Path) -> bool,
    ) -> io::Result<bool> {
        let guard = LockedDirectory::open(&path)?;
        let identity = guard.identity().clone();
        if !confirm(&path) {
            return Ok(false);
        }
        let checked = LockedDirectory::open(&path)?;
        if checked.identity() != &identity {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Output folder changed during confirmation",
            ));
        }
        *self
            .0
            .lock()
            .map_err(|_| io::Error::other("Output grant unavailable"))? = Some((path, identity));
        Ok(true)
    }
    /// Create and hold each catalog-relative output component; no reparse
    /// point or parent traversal is accepted.
    pub(crate) fn prepare(&self, root: &Path, relative: &Path) -> io::Result<PreparedDirectory> {
        use std::path::Component;
        let root_guard = self.authorize(root)?;
        let mut directory = root.to_owned();
        let mut guards = vec![root_guard];
        for component in relative.components() {
            let Component::Normal(name) = component else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid relative output directory",
                ));
            };
            directory.push(name);
            match std::fs::create_dir(&directory) {
                Ok(()) => (),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                Err(error) => return Err(error),
            }
            guards.push(LockedDirectory::open(&directory)?);
        }
        Ok(PreparedDirectory {
            directory,
            _guards: guards,
        })
    }
    /// Returns a held directory guard, preventing root replacement during work.
    pub(crate) fn authorize(&self, path: &Path) -> io::Result<LockedDirectory> {
        let grant = self
            .0
            .lock()
            .map_err(|_| io::Error::other("Output grant unavailable"))?;
        let (allowed, identity) = grant.as_ref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Choose or confirm an output folder for this session",
            )
        })?;
        if allowed != path {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "This output folder has not been confirmed for this session",
            ));
        }
        let guard = LockedDirectory::open(path)?;
        if guard.identity() != identity {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "The selected output folder changed",
            ));
        }
        Ok(guard)
    }
}
pub(crate) struct PreparedDirectory {
    pub directory: PathBuf,
    _guards: Vec<LockedDirectory>,
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn picker_grant_binds_path_and_directory_identity() {
        let root = std::env::temp_dir().join(format!("jxl-out-grant-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let selected = root.join("selected");
        let other = root.join("other");
        std::fs::create_dir(&selected).unwrap();
        std::fs::create_dir(&other).unwrap();
        let grants = OutputDirectoryGrants::default();
        assert!(grants.authorize(&selected).is_err());
        grants.grant_picked(selected.clone()).unwrap();
        assert!(grants.authorize(&other).is_err());
        drop(grants.authorize(&selected).unwrap());
        let prepared = grants
            .prepare(&selected, Path::new("nested/child"))
            .unwrap();
        assert_eq!(prepared.directory, selected.join("nested/child"));
        assert!(std::fs::rename(&selected, root.join("blocked")).is_err());
        assert!(grants.prepare(&selected, Path::new("../escape")).is_err());
        drop(prepared);
        std::fs::rename(&selected, root.join("old")).unwrap();
        std::fs::create_dir(&selected).unwrap();
        assert!(grants.authorize(&selected).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn confirmation_decline_preserves_grant_and_confirmation_pins_directory() {
        let root = std::env::temp_dir().join(format!("jxl-confirm-grant-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let first = root.join("first");
        let second = root.join("second");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        let grants = OutputDirectoryGrants::default();
        grants.grant_picked(first.clone()).unwrap();
        assert!(!grants
            .grant_after_confirmation(second.clone(), |_| false)
            .unwrap());
        assert!(grants.authorize(&first).is_ok());
        assert!(grants.authorize(&second).is_err());
        assert!(grants
            .grant_after_confirmation(second.clone(), |_| {
                assert!(std::fs::rename(&second, root.join("swapped")).is_err());
                true
            })
            .unwrap());
        assert!(grants.authorize(&second).is_ok());
        std::fs::rename(&second, root.join("old")).unwrap();
        std::fs::create_dir(&second).unwrap();
        assert!(grants.authorize(&second).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
