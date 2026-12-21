use crate::catalog;
use serde::Serialize;
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use tauri::{State, WebviewWindow};

#[derive(Clone, Serialize)]
pub struct AuthorizedDrop<'a> {
    pub paths: &'a [PathBuf],
    pub position: tauri::PhysicalPosition<f64>,
}

/// Roots are granted only by a native webview drop, not by arbitrary renderer IPC.
#[derive(Default)]
pub struct DropState {
    grants: Mutex<VecDeque<Vec<String>>>,
    catalog: Arc<Mutex<Catalog>>,
    scan: Mutex<Option<Arc<AtomicBool>>>,
    #[cfg(windows)]
    output_grants: Arc<crate::output_directory_grants::OutputDirectoryGrants>,
}
#[derive(Default)]
struct Catalog {
    ids: HashMap<String, String>,
    paths: HashMap<String, PathBuf>,
    relative_directories: HashMap<String, PathBuf>,
    recovered_identities: HashMap<String, crate::source_identity::SourceIdentity>,
    // Last verified destination identity for saving references after a batch.
    // Never used to authorize a read, conversion, or original action.
    #[cfg(windows)]
    moved_identities: HashMap<String, crate::source_identity::SourceIdentity>,
    // Keep physical recovery bindings for the life of the catalog, including
    // after a path is removed or moved, so hardlink aliases cannot drop them.
    recovered_history: HashMap<(String, String), crate::source_identity::SourceIdentity>,
    #[cfg(windows)]
    mutation: Option<uuid::Uuid>,
    #[cfg(windows)]
    readers: HashMap<String, usize>,
}
#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct RecoveredCatalogEntry {
    pub id: String,
    pub path: PathBuf,
    pub relative: PathBuf,
    pub identity: serde_json::Value,
}

/// Freezes catalog resolution and registration while a prospective source
/// action coordinates every alias. The guard does not authorize or perform a
/// filesystem action; move remains disconnected.
#[cfg(windows)]
pub(crate) struct CatalogMutationLease<'a> {
    state: &'a DropState,
    token: uuid::Uuid,
    aliases: Vec<String>,
    source_id: String,
    source_path: PathBuf,
    expected: crate::source_identity::SourceIdentity,
    may_have_moved: std::cell::Cell<bool>,
}
/// Blocks new readers while existing readers finish; releases on cancellation.
#[cfg(windows)]
struct PendingCatalogMutation {
    catalog: Arc<Mutex<Catalog>>,
    token: uuid::Uuid,
    transferred: bool,
}
#[cfg(windows)]
impl Drop for PendingCatalogMutation {
    fn drop(&mut self) {
        if !self.transferred {
            if let Ok(mut catalog) = self.catalog.lock() {
                if catalog.mutation == Some(self.token) { catalog.mutation = None; }
            }
        }
    }
}
#[cfg(windows)]
impl CatalogMutationLease<'_> {
    pub fn aliases(&self) -> &[String] {
        &self.aliases
    }
    /// Mark immediately before a source action, so an unhandled
    /// failure or unwind invalidates the old catalog entry on drop.
    pub fn mark_source_action_attempt(&self) {
        self.may_have_moved.set(true);
    }
    /// Atomically update the selected catalog entry only after a separately
    /// verified move. This does not authorize or perform filesystem mutation.
    pub fn update_after_move(&self, destination: &Path, cancel: &AtomicBool) -> Result<crate::source_identity::SourceIdentity, String> {
        if !self.may_have_moved.get() {
            return Err("No move attempt was registered.".into());
        }
        if !destination.is_absolute() || destination == self.source_path {
            return Err("Invalid destination.".into());
        }
        let snapshot = crate::source_identity::SourceSnapshot::capture(destination, cancel)
            .map_err(|_| "Moved file identity unavailable.")?;
        let _pin = snapshot
            .pin_read_only(cancel)
            .map_err(|_| "Moved file cannot be pinned.")?;
        if !crate::source_identity::same_verified_output(&snapshot.identity, &self.expected) {
            return Err("Moved file identity differs.".into());
        }
        match std::fs::symlink_metadata(&self.source_path) {
            Ok(_) => return Err("Original path still exists.".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err("Original path cannot be checked.".into()),
        }
        let old_key = catalog_key(&self.source_path);
        let new_key = catalog_key(destination);
        let mut catalog = self
            .state
            .catalog
            .lock()
            .map_err(|_| "File catalog unavailable.")?;
        if catalog.mutation != Some(self.token)
            || catalog.paths.get(&self.source_id) != Some(&self.source_path)
        {
            return Err("Catalog lease changed.".into());
        }
        if catalog
            .ids
            .get(&new_key)
            .is_some_and(|id| id != &self.source_id)
        {
            return Err("Destination already belongs to another catalog entry.".into());
        }
        snapshot
            .assert_unchanged(cancel)
            .map_err(|_| "Moved file changed.")?;
        catalog.ids.remove(&old_key);
        catalog.ids.insert(new_key, self.source_id.clone());
        catalog
            .paths
            .insert(self.source_id.clone(), destination.to_owned());
        catalog
            .relative_directories
            .insert(self.source_id.clone(), PathBuf::new());
        catalog.recovered_identities.remove(&self.source_id);
        catalog.moved_identities.insert(self.source_id.clone(), snapshot.identity.clone());
        self.may_have_moved.set(false);
        Ok(snapshot.identity)
    }
    /// On uncertain action outcome, remove the stale source entry. A future
    /// caller must use this before releasing the lease if its move may have run.
    #[allow(dead_code)]
    pub fn invalidate_uncertain(&self) -> Result<(), String> {
        let mut catalog = self
            .state
            .catalog
            .lock()
            .map_err(|_| "File catalog unavailable.")?;
        if catalog.mutation != Some(self.token) {
            return Err("Catalog lease changed.".into());
        }
        if catalog.paths.get(&self.source_id) == Some(&self.source_path) {
            catalog.ids.remove(&catalog_key(&self.source_path));
            catalog.paths.remove(&self.source_id);
            catalog.moved_identities.remove(&self.source_id);
            catalog.relative_directories.remove(&self.source_id);
            catalog.recovered_identities.remove(&self.source_id);
        }
        self.may_have_moved.set(false);
        Ok(())
    }
}
#[cfg(windows)]
fn catalog_key(path: &Path) -> String {
    display_path(path).to_lowercase()
}

/// Registered before a reader resolves a path and held until its worker ends.
#[cfg(windows)]
pub(crate) struct CatalogReadLease {
    catalog: Arc<Mutex<Catalog>>,
    id: String,
}
#[cfg(windows)]
impl Drop for CatalogReadLease {
    fn drop(&mut self) {
        if let Ok(mut catalog) = self.catalog.lock() {
            if let Some(count) = catalog.readers.get_mut(&self.id) {
                *count -= 1;
                if *count == 0 {
                    catalog.readers.remove(&self.id);
                }
            }
        }
    }
}
#[cfg(windows)]
impl Drop for CatalogMutationLease<'_> {
    fn drop(&mut self) {
        if let Ok(mut catalog) = self.state.catalog.lock() {
            if catalog.mutation == Some(self.token) {
                if self.may_have_moved.get()
                    && catalog.paths.get(&self.source_id) == Some(&self.source_path)
                {
                    catalog.ids.remove(&catalog_key(&self.source_path));
                    catalog.paths.remove(&self.source_id);
                    catalog.moved_identities.remove(&self.source_id);
                    catalog.relative_directories.remove(&self.source_id);
                    catalog.recovered_identities.remove(&self.source_id);
                }
                catalog.mutation = None;
            }
        }
    }
}
impl DropState {
    /// Restricted batch view sharing catalog authorization and mutation state;
    /// picker grants and intake cancellation remain owned by the primary state.
    pub(crate) fn catalog_view(&self) -> Self {
        Self {
            grants: Mutex::new(VecDeque::new()),
            catalog: Arc::clone(&self.catalog),
            scan: Mutex::new(None),
            #[cfg(windows)]
            output_grants: Arc::clone(&self.output_grants),
        }
    }
    #[cfg(windows)]
    pub(crate) fn output_grants(
        &self,
    ) -> Arc<crate::output_directory_grants::OutputDirectoryGrants> {
        Arc::clone(&self.output_grants)
    }
    /// Preliminary discovery for quiescing thumbnails. The definitive alias
    /// set must be checked again after acquiring the mutation lease.
    #[cfg(windows)]
    pub(crate) fn discover_catalog_aliases(
        &self,
        id: &str,
        expected: &crate::source_identity::SourceIdentity,
        cancel: &AtomicBool,
    ) -> Result<Vec<String>, String> {
        self.discover_move_aliases(id, expected, cancel, &mut crate::original_move_transaction::LockWait::default())
            .map_err(|error| error.to_string())
    }

    /// Move admission retains OS errors so the batch can defer only genuine
    /// sharing conflicts, rather than inferring them from error text.
    #[cfg(windows)]
    pub(crate) fn discover_move_aliases(
        &self,
        id: &str,
        expected: &crate::source_identity::SourceIdentity,
        cancel: &AtomicBool,
        wait: &mut crate::original_move_transaction::LockWait,
    ) -> std::io::Result<Vec<String>> {
        let catalog = self
            .catalog
            .lock()
            .map_err(|_| std::io::Error::other("File catalog unavailable."))?;
        if catalog.mutation.is_some() {
            return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "Another catalog mutation is active."));
        }
        let path = catalog
            .paths
            .get(id)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "File is not in the authorized catalog."))?;
        let snapshot = wait.retry(cancel, || crate::source_identity::SourceSnapshot::capture(path, cancel))?;
        if &snapshot.identity != expected {
            return Err(crate::source_identity::identity_mismatch(expected, &snapshot.identity, "Source changed since conversion."));
        }
        let key = (expected.device.clone(), expected.inode.clone());
        let mut aliases = Vec::new();
        for (candidate, path) in &catalog.paths {
            if cancel.load(Ordering::Acquire) {
                return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "Catalog operation cancelled."));
            }
            let identity = match wait.retry(cancel, || crate::source_identity::catalog_identity_key(path)) {
                Ok(identity) => identity,
                // A removed unrelated queue entry cannot currently hold a
                // reader or alias. The mutation reservation independently
                // drains all catalog readers and prevents new ones.
                Err(error) if candidate != id && error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if identity == key {
                aliases.push(candidate.clone());
            }
        }
        if !aliases.iter().any(|candidate| candidate == id) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Source alias identity changed."));
        }
        snapshot.assert_unchanged(cancel)?;
        aliases.sort();
        Ok(aliases)
    }
    /// Atomically register a reader and resolve its catalog path. Keep the
    /// returned lease alive in the worker even if its caller times out.
    #[cfg(windows)]
    pub(crate) fn begin_catalog_read(
        &self,
        id: &str,
    ) -> Result<(PathBuf, CatalogReadLease), String> {
        let mut catalog = self
            .catalog
            .lock()
            .map_err(|_| "File catalog unavailable.")?;
        if catalog.mutation.is_some() {
            return Err("File catalog is temporarily unavailable.".into());
        }
        let path = catalog
            .paths
            .get(id)
            .cloned()
            .ok_or("File is not in the authorized catalog.")?;
        let count = catalog.readers.entry(id.to_owned()).or_insert(0);
        *count = count.checked_add(1).ok_or("Too many catalog readers.")?;
        Ok((
            path,
            CatalogReadLease {
                catalog: self.catalog.clone(),
                id: id.to_owned(),
            },
        ))
    }
    /// Run on a worker. All known aliases are determined by opened file IDs;
    /// inability to inspect any catalog entry fails closed. Existing readers
    /// still require separate quiescence before any possible action.
    #[cfg(windows)]
    pub(crate) fn begin_catalog_mutation(
        &self,
        id: &str,
        expected: &crate::source_identity::SourceIdentity,
        cancel: &AtomicBool,
    ) -> Result<CatalogMutationLease<'_>, String> {
        self.begin_move_mutation_inner(id, expected, cancel, None, &mut crate::original_move_transaction::LockWait::default())
            .map_err(|error| error.to_string())
    }

    #[cfg(windows)]
    pub(crate) async fn wait_move_mutation(
        &self,
        id: &str,
        expected: &crate::source_identity::SourceIdentity,
        cancel: &AtomicBool,
        wait: &mut crate::original_move_transaction::LockWait,
    ) -> std::io::Result<CatalogMutationLease<'_>> {
        let token = uuid::Uuid::new_v4();
        {
            let mut catalog = self.catalog.lock().map_err(|_| std::io::Error::other("File catalog unavailable."))?;
            if catalog.mutation.is_some() { return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "Another catalog mutation is active.")); }
            if cancel.load(Ordering::Acquire) { return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "Catalog operation cancelled.")); }
            catalog.mutation = Some(token);
        }
        let mut pending = PendingCatalogMutation { catalog: Arc::clone(&self.catalog), token, transferred: false };
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(120);
        loop {
            if cancel.load(Ordering::Acquire) { return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "Catalog operation cancelled.")); }
            let ready = {
                let catalog = self.catalog.lock().map_err(|_| std::io::Error::other("File catalog unavailable."))?;
                if catalog.mutation != Some(token) { return Err(std::io::Error::other("Catalog reservation changed.")); }
                catalog.readers.is_empty()
            };
            if ready {
                let lease = self.begin_move_mutation_inner(id, expected, cancel, Some(token), wait)?;
                pending.transferred = true;
                return Ok(lease);
            }
            if wait.is_immediate() { return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "Catalog readers are still active.")); }
            if tokio::time::Instant::now() >= deadline { return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "Catalog readers did not finish in time.")); }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }

    #[cfg(windows)]
    fn begin_move_mutation_inner(
        &self,
        id: &str,
        expected: &crate::source_identity::SourceIdentity,
        cancel: &AtomicBool,
        reservation: Option<uuid::Uuid>,
        wait: &mut crate::original_move_transaction::LockWait,
    ) -> std::io::Result<CatalogMutationLease<'_>> {
        let mut catalog = self
            .catalog
            .lock()
            .map_err(|_| std::io::Error::other("File catalog unavailable."))?;
        if catalog.mutation != reservation {
            return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "Another catalog mutation is active."));
        }
        if !catalog.readers.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "Catalog readers are still active."));
        }
        let path = catalog
            .paths
            .get(id)
            .cloned()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "File is not in the authorized catalog."))?;
        let snapshot = wait.retry(cancel, || crate::source_identity::SourceSnapshot::capture(&path, cancel))?;
        if &snapshot.identity != expected {
            return Err(crate::source_identity::identity_mismatch(expected, &snapshot.identity, "Source changed since conversion."));
        }
        let key = (expected.device.clone(), expected.inode.clone());
        let mut aliases = Vec::new();
        for (candidate, path) in &catalog.paths {
            if cancel.load(Ordering::Acquire) {
                return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "Catalog operation cancelled."));
            }
            let candidate_key = match wait.retry(cancel, || crate::source_identity::catalog_identity_key(path)) {
                Ok(identity) => identity,
                Err(error) if candidate != id && error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if candidate_key == key {
                aliases.push(candidate.clone());
            }
        }
        if !aliases.iter().any(|candidate| candidate == id) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Source alias identity changed."));
        }
        snapshot.assert_unchanged(cancel)?;
        aliases.sort();
        let token = reservation.unwrap_or_else(uuid::Uuid::new_v4);
        catalog.mutation = Some(token);
        Ok(CatalogMutationLease {
            state: self,
            token,
            aliases,
            source_id: id.to_owned(),
            source_path: path,
            expected: expected.clone(),
            may_have_moved: std::cell::Cell::new(false),
        })
    }
    pub(crate) fn begin_scan(&self) -> Result<ScanGuard<'_>, String> {
        let mut slot = self.scan.lock().map_err(|_| "Intake unavailable.")?;
        if slot.is_some() {
            return Err("An intake scan is already running.".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *slot = Some(cancel.clone());
        Ok(ScanGuard {
            state: self,
            cancel,
        })
    }
    fn cancel_scan(&self) -> Result<(), String> {
        let slot = self.scan.lock().map_err(|_| "Intake unavailable.")?;
        if let Some(cancel) = slot.as_ref() {
            cancel.store(true, Ordering::Release);
        }
        Ok(())
    }
    pub(crate) fn resolve_id(&self, id: &str) -> Result<PathBuf, String> {
        let catalog = self
            .catalog
            .lock()
            .map_err(|_| "File catalog unavailable.".to_owned())?;
        #[cfg(windows)]
        if catalog.mutation.is_some() {
            return Err("File catalog is temporarily unavailable.".into());
        }
        catalog
            .paths
            .get(id)
            .cloned()
            .ok_or_else(|| "File is not in the authorized catalog.".to_owned())
    }
    #[cfg(windows)]
    pub(crate) fn retry_catalog_id(&self, path: &Path, fallback: &str) -> Result<String, String> {
        let catalog = self.catalog.lock().map_err(|_| "File catalog unavailable.")?;
        Ok(catalog.ids.get(&catalog_key(path)).cloned().unwrap_or_else(|| fallback.to_owned()))
    }
    /// Restore a retry's missing catalog entry without creating recovery
    /// history. Existing recovery restrictions for the physical file survive.
    #[cfg(windows)]
    pub(crate) fn restore_retry_original(
        &self,
        id: &str,
        path: &Path,
        expected: &crate::source_identity::SourceIdentity,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        if uuid::Uuid::parse_str(id).is_err() || !path.is_absolute() {
            return Err("Invalid original retry identity.".into());
        }
        let snapshot = crate::source_identity::SourceSnapshot::capture(path, cancel)
            .map_err(|_| "Original retry source unavailable.")?;
        if &snapshot.identity != expected {
            return Err("Original retry source changed.".into());
        }
        let pin = snapshot
            .pin_read_only(cancel)
            .map_err(|_| "Original retry source cannot be pinned.")?;
        let mut catalog = self
            .catalog
            .lock()
            .map_err(|_| "File catalog unavailable.")?;
        if catalog.mutation.is_some()
            || !catalog.readers.is_empty()
            || catalog.paths.contains_key(id)
            || catalog.ids.contains_key(&catalog_key(path))
        {
            return Err("Original retry conflicts with the current catalog.".into());
        }
        let recovered = catalog
            .recovered_history
            .get(&(expected.device.clone(), expected.inode.clone()))
            .cloned();
        if recovered
            .as_ref()
            .is_some_and(|recorded| recorded != expected)
        {
            return Err("Recovered original identity changed; review it again.".into());
        }
        snapshot
            .assert_unchanged(cancel)
            .map_err(|_| "Original retry source changed.")?;
        pin.assert_unchanged(cancel)
            .map_err(|_| "Original retry source changed.")?;
        if cancel.load(Ordering::Acquire) {
            return Err("Original retry cancelled.".into());
        }
        catalog.ids.insert(catalog_key(path), id.to_owned());
        catalog.paths.insert(id.to_owned(), path.to_owned());
        catalog
            .relative_directories
            .insert(id.to_owned(), PathBuf::new());
        if let Some(recorded) = recovered {
            catalog.recovered_identities.insert(id.to_owned(), recorded);
        }
        Ok(())
    }
    /// Atomic private handoff. Every identity is pinned and rechecked before
    /// a single catalog mutation; callers must separately obtain user approval.
    #[cfg(windows)]
    pub(crate) fn register_recovered_batch(
        &self,
        entries: &[RecoveredCatalogEntry],
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        use std::collections::HashSet;
        if entries.is_empty() || entries.len() > 10_000 || cancel.load(Ordering::Acquire) {
            return Err("Invalid or cancelled recovered file selection.".into());
        }
        let mut ids = HashSet::new();
        let mut paths = HashSet::new();
        let mut file_ids = HashSet::new();
        let mut checked = Vec::with_capacity(entries.len());
        for entry in entries {
            if cancel.load(Ordering::Acquire)
                || uuid::Uuid::parse_str(&entry.id).is_err()
                || !entry.path.is_absolute()
                || entry.relative.components().any(|c| {
                    !matches!(
                        c,
                        std::path::Component::Normal(_) | std::path::Component::CurDir
                    )
                })
                || entry.identity.as_object().is_none_or(|o| o.len() != 6)
                || !ids.insert(entry.id.clone())
                || !paths.insert(catalog_key(&entry.path))
            {
                return Err("Invalid or duplicate recovered file identity.".into());
            }
            let expected: crate::source_identity::SourceIdentity =
                serde_json::from_value(entry.identity.clone())
                    .map_err(|_| "Invalid recovered file identity.")?;
            if expected.sha256.len() != 64
                || !expected.sha256.bytes().all(|b| b.is_ascii_hexdigit())
                || expected.device.parse::<u64>().is_err()
                || !expected.inode.parse::<u64>().is_ok_and(|n| n != 0)
                || expected.modified.parse::<i128>().is_err()
                || expected.changed.parse::<i128>().is_err()
                || !file_ids.insert((expected.device.clone(), expected.inode.clone()))
            {
                return Err("Invalid recovered file identity.".into());
            }
            let snapshot = crate::source_identity::SourceSnapshot::capture(&entry.path, cancel)
                .map_err(|_| "Could not verify recovered file.")?;
            if snapshot.identity != expected {
                return Err("Recovered file changed; review it again.".into());
            }
            let pin = snapshot
                .pin_read_only(cancel)
                .map_err(|_| "Could not verify recovered file.")?;
            checked.push((snapshot, pin, expected));
        }
        let mut catalog = self
            .catalog
            .lock()
            .map_err(|_| "File catalog unavailable.")?;
        if catalog.mutation.is_some()
            || !catalog.readers.is_empty()
            || entries.iter().any(|e| {
                catalog.paths.contains_key(&e.id) || catalog.ids.contains_key(&catalog_key(&e.path))
            })
        {
            return Err("Recovered file conflicts with the current catalog.".into());
        }
        for (snapshot, pin, _) in &checked {
            if cancel.load(Ordering::Acquire) {
                return Err("Recovered file selection cancelled.".into());
            }
            snapshot
                .assert_unchanged(cancel)
                .map_err(|_| "Recovered file changed; review it again.")?;
            pin.assert_unchanged(cancel)
                .map_err(|_| "Recovered file changed; review it again.")?;
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Recovered file selection cancelled.".into());
        }
        for (entry, (_, _, expected)) in entries.iter().zip(checked) {
            catalog.recovered_history.insert(
                (expected.device.clone(), expected.inode.clone()),
                expected.clone(),
            );
            catalog
                .ids
                .insert(catalog_key(&entry.path), entry.id.clone());
            catalog.paths.insert(entry.id.clone(), entry.path.clone());
            catalog
                .relative_directories
                .insert(entry.id.clone(), entry.relative.clone());
            catalog
                .recovered_identities
                .insert(entry.id.clone(), expected);
        }
        Ok(())
    }
    #[cfg(all(test, windows))]
    pub(crate) fn register_recovered(
        &self,
        id: &str,
        path: &Path,
        relative: &Path,
        recorded: &serde_json::Value,
    ) -> Result<(), String> {
        self.register_recovered_batch(
            &[RecoveredCatalogEntry {
                id: id.into(),
                path: path.into(),
                relative: relative.into(),
                identity: recorded.clone(),
            }],
            &AtomicBool::new(false),
        )
    }
    pub(crate) fn resolve_bound(
        &self,
        id: &str,
    ) -> Result<(PathBuf, Option<crate::source_identity::SourceIdentity>), String> {
        let catalog = self
            .catalog
            .lock()
            .map_err(|_| "File catalog unavailable.")?;
        #[cfg(windows)]
        if catalog.mutation.is_some() {
            return Err("File catalog is temporarily unavailable.".into());
        }
        let path = catalog
            .paths
            .get(id)
            .cloned()
            .ok_or("File is not in the authorized catalog.")?;
        Ok((path, catalog.recovered_identities.get(id).cloned()))
    }
    pub(crate) fn recovered_history(
        &self,
    ) -> Result<HashMap<(String, String), crate::source_identity::SourceIdentity>, String> {
        self.catalog
            .lock()
            .map(|catalog| catalog.recovered_history.clone())
            .map_err(|_| "File catalog unavailable.".into())
    }
    #[cfg(all(windows, feature = "experimental-batch"))]
    pub(crate) fn saved_location(
        &self,
        id: &str,
        admitted: &Path,
    ) -> Result<(PathBuf, PathBuf, Option<crate::source_identity::SourceIdentity>), String> {
        let catalog = self.catalog.lock().map_err(|_| "File catalog unavailable.")?;
        if catalog.mutation.is_some() {
            return Err("File catalog is temporarily unavailable.".into());
        }
        // Invalidated rows retain only the original, previously admitted path.
        let Some(path) = catalog.paths.get(id) else {
            return Ok((admitted.to_owned(), PathBuf::new(), None));
        };
        let relative = catalog.relative_directories.get(id).cloned().unwrap_or_default();
        let moved = if path == admitted {
            None
        } else {
            Some(catalog.moved_identities.get(id).cloned().ok_or("Moved original was not verified.")?)
        };
        Ok((path.clone(), relative, moved))
    }
    pub(crate) fn resolve_queue_entry(&self, id: &str) -> Result<(PathBuf, PathBuf), String> {
        let catalog = self
            .catalog
            .lock()
            .map_err(|_| "File catalog unavailable.".to_owned())?;
        #[cfg(windows)]
        if catalog.mutation.is_some() {
            return Err("File catalog is temporarily unavailable.".into());
        }
        let path = catalog
            .paths
            .get(id)
            .cloned()
            .ok_or_else(|| "File is not in the authorized catalog.".to_owned())?;
        let relative = catalog
            .relative_directories
            .get(id)
            .cloned()
            .ok_or_else(|| "File's relative directory is unavailable.".to_owned())?;
        Ok((path, relative))
    }
    pub fn grant(&self, paths: &[PathBuf]) {
        if paths.is_empty() || paths.len() > 10_000 {
            return;
        }
        let Ok(mut grants) = self.grants.lock() else {
            return;
        };
        if grants.len() >= 8 {
            grants.pop_front();
        }
        grants.push_back(
            paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
        );
    }
    fn consume(&self, requested: &[String]) -> Result<(), String> {
        let mut grants = self
            .grants
            .lock()
            .map_err(|_| "Drop authorization unavailable.")?;
        let index = grants
            .iter()
            .position(|grant| grant == requested)
            .ok_or("The files were not authorized by a native drop event.")?;
        grants.remove(index);
        Ok(())
    }
}

pub(crate) struct ScanGuard<'a> {
    state: &'a DropState,
    pub(crate) cancel: Arc<AtomicBool>,
}
impl Drop for ScanGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.state.scan.lock() {
            if slot
                .as_ref()
                .is_some_and(|value| Arc::ptr_eq(value, &self.cancel))
            {
                *slot = None;
            }
        }
    }
}

#[tauri::command]
pub fn cancel_intake(window: WebviewWindow, state: State<'_, DropState>) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Untrusted window.".into());
    }
    state.cancel_scan()
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputFile {
    id: String,
    path: String,
    name: String,
    directory: String,
    extension: String,
    size: u64,
    relative_directory: String,
}
impl InputFile {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
}

/// Project existing catalog entries for a renderer reload. This never registers
/// a path or grants access; callers must run it off the async/UI thread.
pub(crate) fn snapshot_catalog_files(
    state: &DropState,
    ids: &[String],
) -> Result<Vec<InputFile>, String> {
    let mut files = Vec::with_capacity(ids.len());
    for id in ids {
        let (path, relative) = match state.resolve_queue_entry(id) {
            Ok(entry) => entry,
            Err(error) if error == "File is not in the authorized catalog." => continue,
            Err(error) => return Err(error),
        };
        files.push(InputFile {
            id: id.clone(),
            path: display_path(&path),
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            directory: path.parent().map(display_path).unwrap_or_default(),
            extension: path
                .extension()
                .map(|v| format!(".{}", v.to_string_lossy()))
                .unwrap_or_default(),
            // Size is display-only. Conversion separately reopens and validates
            // its source, including when metadata is unavailable at reload.
            size: std::fs::metadata(&path).map(|v| v.len()).unwrap_or(0),
            relative_directory: display_path(&relative),
        });
    }
    Ok(files)
}
#[derive(Serialize)]
pub struct IntakeError {
    path: String,
    message: String,
}
#[derive(Serialize)]
pub struct IntakeResult {
    pub(crate) files: Vec<InputFile>,
    errors: Vec<IntakeError>,
    cancelled: bool,
}

pub(crate) fn display_path(path: &Path) -> String {
    let value = path.to_string_lossy();
    if cfg!(windows) {
        if let Some(rest) = value.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{}", rest);
        }
        if let Some(rest) = value.strip_prefix(r"\\?\") {
            return rest.to_owned();
        }
    }
    value.into_owned()
}

#[tauri::command]
pub async fn intake_dropped_paths(
    paths: Vec<String>,
    exclude_names: Option<Vec<String>>,
    window: WebviewWindow,
    state: State<'_, DropState>,
) -> Result<IntakeResult, String> {
    if window.label() != "main" {
        return Err("Untrusted window.".into());
    }
    if paths.is_empty() || paths.len() > 10_000 {
        return Err("Invalid number of dropped paths.".into());
    }
    let names = exclude_names.unwrap_or_default();
    if names.len() > 100
        || names.iter().any(|n| {
            n.is_empty() || n == "." || n == ".." || n.len() > 255 || n.contains(['/', '\\'])
        })
    {
        return Err("Invalid excluded directory names.".into());
    }
    let scan = state.begin_scan()?;
    state.consume(&paths)?;
    let cancel = scan.cancel.clone();
    let roots: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let discovery = tauri::async_runtime::spawn_blocking(move || {
        catalog::discover_cancellable(&roots, &names, &cancel)
    })
    .await
    .map_err(|_| "Could not inspect dropped paths.")?;
    build_result(discovery, &state)
}

pub(crate) fn build_result(
    discovery: catalog::IntakeResult,
    state: &DropState,
) -> Result<IntakeResult, String> {
    build_result_after(discovery, state, || Ok(()))
}

/// Run the last fallible handoff under the catalog lock before registering any
/// paths. Callers must not reenter the catalog from the commit callback.
pub(crate) fn build_result_after(
    discovery: catalog::IntakeResult,
    state: &DropState,
    commit: impl FnOnce() -> Result<(), String>,
) -> Result<IntakeResult, String> {
    let mut catalog = state
        .catalog
        .lock()
        .map_err(|_| "File catalog unavailable.")?;
    #[cfg(windows)]
    if catalog.mutation.is_some() {
        return Err("File catalog is temporarily unavailable.".into());
    }
    commit()?;
    let files = discovery
        .files
        .into_iter()
        .map(|file| {
            let path = display_path(&file.path);
            let key = if cfg!(windows) {
                path.to_lowercase()
            } else {
                path.clone()
            };
            let id = catalog
                .ids
                .entry(key)
                .or_insert_with(|| uuid::Uuid::new_v4().to_string())
                .clone();
            catalog.paths.insert(id.clone(), file.path.clone());
            catalog
                .relative_directories
                .insert(id.clone(), file.relative_directory.clone());
            let extension = file
                .path
                .extension()
                .map(|v| format!(".{}", v.to_string_lossy()))
                .unwrap_or_default();
            InputFile {
                id,
                path,
                name: file
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                directory: file.path.parent().map(display_path).unwrap_or_default(),
                extension,
                size: file.size,
                relative_directory: display_path(&file.relative_directory),
            }
        })
        .collect();
    let errors = discovery
        .errors
        .into_iter()
        .map(|err| IntakeError {
            path: display_path(&err.path),
            message: err.message,
        })
        .collect();
    Ok(IntakeResult {
        files,
        errors,
        cancelled: discovery.cancelled,
    })
}

pub(crate) fn cancelled_result() -> IntakeResult {
    IntakeResult {
        files: vec![],
        errors: vec![],
        cancelled: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn recovered_batch_registration_is_atomic_for_invalid_changed_cancelled_and_conflicting_items()
    {
        use std::fs;
        let root =
            std::env::temp_dir().join(format!("jxl-recovered-bulk-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let paths = [root.join("a.png"), root.join("b.png")];
        fs::write(&paths[0], b"first").unwrap();
        fs::write(&paths[1], b"second").unwrap();
        let cancel = AtomicBool::new(false);
        let entries: Vec<_> = paths
            .iter()
            .map(|path| RecoveredCatalogEntry {
                id: uuid::Uuid::new_v4().to_string(),
                path: path.clone(),
                relative: PathBuf::new(),
                identity: serde_json::to_value(
                    crate::source_identity::SourceSnapshot::capture(path, &cancel)
                        .unwrap()
                        .identity,
                )
                .unwrap(),
            })
            .collect();
        let state = DropState::default();
        let mut bad = entries.clone();
        bad[1].identity.as_object_mut().unwrap().remove("sha256");
        assert!(state.register_recovered_batch(&bad, &cancel).is_err());
        assert!(state.resolve_id(&entries[0].id).is_err());
        cancel.store(true, Ordering::Release);
        assert!(state.register_recovered_batch(&entries, &cancel).is_err());
        assert!(state.resolve_id(&entries[0].id).is_err());
        cancel.store(false, Ordering::Release);
        fs::write(&paths[1], b"changed").unwrap();
        assert!(state.register_recovered_batch(&entries, &cancel).is_err());
        assert!(state.resolve_id(&entries[0].id).is_err());
        fs::write(&paths[1], b"second").unwrap();
        let mut refreshed = entries.clone();
        refreshed[1].identity = serde_json::to_value(
            crate::source_identity::SourceSnapshot::capture(&paths[1], &cancel)
                .unwrap()
                .identity,
        )
        .unwrap();
        let mut duplicate = refreshed.clone();
        duplicate[1].id = duplicate[0].id.clone();
        assert!(state.register_recovered_batch(&duplicate, &cancel).is_err());
        assert!(state.resolve_id(&entries[0].id).is_err());
        state.register_recovered_batch(&refreshed, &cancel).unwrap();
        for entry in &refreshed {
            assert_eq!(state.resolve_bound(&entry.id).unwrap().0, entry.path);
        }
        let mut conflict = refreshed.clone();
        conflict[0].id = uuid::Uuid::new_v4().to_string();
        assert!(state.register_recovered_batch(&conflict, &cancel).is_err());
        assert!(state.resolve_id(&conflict[0].id).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn a_drop_grants_only_the_exact_path_list_once() {
        let state = DropState::default();
        let path = PathBuf::from(r"C:\photos\example.jpg");
        let text = path.to_string_lossy().into_owned();
        state.grant(&[path]);
        assert!(state.consume(&[r"C:\other\secret.jpg".into()]).is_err());
        assert!(state.consume(std::slice::from_ref(&text)).is_ok());
        assert!(state.consume(&[text]).is_err());
    }
    #[test]
    fn renderer_snapshot_resolves_only_existing_catalog_entries_without_granting() {
        let root =
            std::env::temp_dir().join(format!("jxl-session-snapshot-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("one.png");
        std::fs::write(&source, b"data").unwrap();
        let state = DropState::default();
        let admitted = build_result(catalog::discover(&[source], &[]), &state).unwrap();
        let id = admitted.files[0].id.clone();
        let unknown = uuid::Uuid::new_v4().to_string();
        let restored = snapshot_catalog_files(&state, &[unknown.clone(), id.clone()]).unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].id, id);
        assert_eq!(restored[0].size, 4);
        assert!(state.resolve_id(&unknown).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn scan_cancellation_is_scoped_and_concurrent_scans_are_rejected() {
        let state = DropState::default();
        let first = state.begin_scan().unwrap();
        assert!(state.begin_scan().is_err());
        state.cancel_scan().unwrap();
        assert!(first.cancel.load(Ordering::Acquire));
        drop(first);
        let second = state.begin_scan().unwrap();
        assert!(!second.cancel.load(Ordering::Acquire));
    }
    #[cfg(windows)]
    #[test]
    fn alias_checks_wait_for_a_temporarily_locked_catalog_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!("jxl-catalog-lock-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let other = root.join("other.png");
        std::fs::write(&source, b"source").unwrap();
        std::fs::write(&other, b"other").unwrap();
        let state = DropState::default();
        let result = build_result(catalog::discover(&[source.clone(), other.clone()], &[]), &state).unwrap();
        let id = result.files.iter().find(|f| f.name == "source.png").unwrap().id.clone();
        let cancel = AtomicBool::new(false);
        let expected = crate::source_identity::SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        for (mutation, locked_path) in [(false, &other), (true, &other), (false, &source), (true, &source)] {
            let locked = std::fs::OpenOptions::new().read(true).share_mode(0).open(locked_path).unwrap();
            let release = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(350));
                drop(locked);
            });
            if mutation {
                let lease = state.begin_catalog_mutation(&id, &expected, &cancel).unwrap();
                assert_eq!(lease.aliases(), &[id.clone()]);
            } else {
                assert_eq!(state.discover_catalog_aliases(&id, &expected, &cancel).unwrap(), vec![id.clone()]);
            }
            release.join().unwrap();
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn mutation_lease_finds_hardlink_aliases_and_blocks_catalog_changes() {
        let root = std::env::temp_dir().join(format!("jxl-catalog-lease-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let a = root.join("a.png");
        let alias = root.join("alias.png");
        let other = root.join("other.png");
        std::fs::write(&a, b"original").unwrap();
        std::fs::hard_link(&a, &alias).unwrap();
        std::fs::write(&other, b"other").unwrap();
        let state = DropState::default();
        let discovered = catalog::discover(&[a.clone(), alias.clone(), other.clone()], &[]);
        let result = build_result(discovered, &state).unwrap();
        assert_eq!(result.files.len(), 3);
        let id = result
            .files
            .iter()
            .find(|f| f.name == "a.png")
            .unwrap()
            .id
            .clone();
        let alias_id = result
            .files
            .iter()
            .find(|f| f.name == "alias.png")
            .unwrap()
            .id
            .clone();
        let other_id = result
            .files
            .iter()
            .find(|f| f.name == "other.png")
            .unwrap()
            .id
            .clone();
        let cancel = AtomicBool::new(false);
        let expected = crate::source_identity::SourceSnapshot::capture(&a, &cancel)
            .unwrap()
            .identity;
        let (_path, reader) = state.begin_catalog_read(&alias_id).unwrap();
        assert!(state
            .begin_catalog_mutation(&id, &expected, &cancel)
            .is_err());
        drop(reader);
        let lease = state
            .begin_catalog_mutation(&id, &expected, &cancel)
            .unwrap();
        assert_eq!(lease.aliases().len(), 2);
        assert!(lease.aliases().contains(&id));
        assert!(lease.aliases().contains(&alias_id));
        assert!(!lease.aliases().contains(&other_id));
        assert!(state.resolve_id(&id).is_err());
        assert!(state.begin_catalog_read(&alias_id).is_err());
        assert!(state.resolve_queue_entry(&other_id).is_err());
        assert!(state
            .begin_catalog_mutation(&id, &expected, &cancel)
            .is_err());
        assert!(build_result(catalog::discover(&[a.clone()], &[]), &state).is_err());
        drop(lease);
        assert!(state.resolve_id(&id).is_ok());
        let mut wrong = expected.clone();
        wrong.sha256 = "0".repeat(64);
        assert!(state.begin_catalog_mutation(&id, &wrong, &cancel).is_err());
        cancel.store(true, Ordering::Release);
        assert!(state
            .begin_catalog_mutation(&id, &expected, &cancel)
            .is_err());
        cancel.store(false, Ordering::Release);
        assert!(state.resolve_id(&id).is_ok());
        std::fs::remove_file(&other).unwrap();
        // A stale unrelated queue entry must not block the valid original.
        let before = state.discover_catalog_aliases(&id, &expected, &cancel).unwrap();
        let lease = state.begin_catalog_mutation(&id, &expected, &cancel).unwrap();
        assert_eq!(lease.aliases().len(), 2);
        drop(lease);
        // If the missing path reappears as a hardlink between the two scans,
        // the changed alias set must be visible to the move coordinator.
        std::fs::hard_link(&a, &other).unwrap();
        if let Ok(lease) = state.begin_catalog_mutation(&id, &expected, &cancel) {
            assert_ne!(lease.aliases(), before.as_slice());
            assert!(lease.aliases().contains(&other_id));
        } else {
            // NTFS may update ChangeTime when a hardlink is created, in
            // which case the stale full identity itself rejects the move.
            let current = crate::source_identity::SourceSnapshot::capture(&a, &cancel).unwrap();
            assert_ne!(current.identity, expected);
        }
        std::fs::remove_file(&other).unwrap();
        assert!(state.resolve_id(&id).is_ok());
        std::fs::remove_file(&a).unwrap();
        assert!(state.begin_catalog_mutation(&id, &expected, &cancel).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn moved_catalog_entry_updates_atomically_and_uncertain_move_invalidates() {
        let root =
            std::env::temp_dir().join(format!("jxl-catalog-update-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let alias = root.join("alias.png");
        let moved = root.join("moved.png");
        std::fs::write(&source, b"original").unwrap();
        std::fs::hard_link(&source, &alias).unwrap();
        let state = DropState::default();
        let result = build_result(
            catalog::discover(&[source.clone(), alias.clone()], &[]),
            &state,
        )
        .unwrap();
        let id = result
            .files
            .iter()
            .find(|f| f.name == "source.png")
            .unwrap()
            .id
            .clone();
        let alias_id = result
            .files
            .iter()
            .find(|f| f.name == "alias.png")
            .unwrap()
            .id
            .clone();
        let cancel = AtomicBool::new(false);
        let expected = crate::source_identity::SourceSnapshot::capture(&source, &cancel)
            .unwrap()
            .identity;
        let lease = state
            .begin_catalog_mutation(&id, &expected, &cancel)
            .unwrap();
        assert!(lease.update_after_move(&alias, &cancel).is_err());
        lease.mark_source_action_attempt();
        std::fs::rename(&source, &moved).unwrap();
        // Another catalog ID for the same hard-link path is still a collision.
        assert!(lease.update_after_move(&alias, &cancel).is_err());
        lease.update_after_move(&moved, &cancel).unwrap();
        assert!(state.resolve_id(&id).is_err());
        drop(lease);
        assert_eq!(state.resolve_id(&id).unwrap(), moved);
        assert_eq!(
            state.resolve_id(&alias_id).unwrap(),
            std::fs::canonicalize(&alias).unwrap()
        );
        let expected = crate::source_identity::SourceSnapshot::capture(&moved, &cancel)
            .unwrap()
            .identity;
        let lease = state
            .begin_catalog_mutation(&id, &expected, &cancel)
            .unwrap();
        let uncertain = root.join("uncertain.png");
        lease.mark_source_action_attempt();
        std::fs::rename(&moved, &uncertain).unwrap();
        drop(lease);
        assert!(state.resolve_id(&id).is_err());
        assert_eq!(
            state.resolve_id(&alias_id).unwrap(),
            std::fs::canonicalize(&alias).unwrap()
        );
        assert_eq!(std::fs::read(&uncertain).unwrap(), b"original");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn repeated_intake_preserves_ids_and_individual_errors() {
        let root = std::env::temp_dir().join(format!("jxl-drop-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let file = root.join("photo.png");
        std::fs::write(&file, b"fixture").unwrap();
        let state = DropState::default();
        let discover = || catalog::discover(&[file.clone(), root.join("missing.png")], &[]);
        let first = build_result(discover(), &state).unwrap();
        let second = build_result(discover(), &state).unwrap();
        assert_eq!(first.files.len(), 1);
        assert_eq!(first.errors.len(), 1);
        assert_eq!(first.files[0].id, second.files[0].id);
        assert_eq!(
            state.resolve_id(&first.files[0].id).unwrap(),
            std::fs::canonicalize(&file).unwrap()
        );
        assert_eq!(
            state.resolve_queue_entry(&first.files[0].id).unwrap().1,
            PathBuf::new()
        );
        assert!(state.resolve_queue_entry("unknown-id").is_err());
        assert!(state.resolve_id("unknown-id").is_err());
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
