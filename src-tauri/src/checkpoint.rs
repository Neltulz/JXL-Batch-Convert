//! Durable batch snapshots. This module does not authorize filesystem actions or
//! automatically resume work: recovery must separately verify source identity.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

const MAX_FILES: usize = 10_000;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum QueueState {
    Pending,
    Active,
    Finished,
    Succeeded,
    Failed,
    Skipped,
}

/// File and result details are retained as JSON until the corresponding Tauri
/// domain schemas are ported. They must not be trusted to authorize recovery.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub version: u8,
    pub settings: Value,
    pub files: Vec<Value>,
    pub states: BTreeMap<String, QueueState>,
    pub modified: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub results: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub identities: BTreeMap<String, Value>,
}

impl Checkpoint {
    pub fn validate(&self) -> io::Result<()> {
        if self.version != 1 || !self.settings.is_object() || self.files.len() > MAX_FILES {
            return Err(invalid(
                "Invalid checkpoint version, settings or file count",
            ));
        }
        let mut ids = BTreeSet::new();
        for file in &self.files {
            let object = file.as_object().ok_or_else(|| invalid("Invalid file"))?;
            let id = object
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("Missing file ID"))?;
            let path = object
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("Missing file path"))?;
            if !valid_uuid(id)
                || path.is_empty()
                || path.encode_utf16().count() > 32767
                || !ids.insert(id)
            {
                return Err(invalid("Invalid or duplicate file ID or path"));
            }
        }
        if self.states.len() != ids.len()
            || self.states.keys().any(|id| !ids.contains(id.as_str()))
            || self.results.keys().any(|id| !ids.contains(id.as_str()))
            || self.identities.keys().any(|id| !ids.contains(id.as_str()))
            || self.modified.keys().any(|id| !ids.contains(id.as_str()))
        {
            return Err(invalid("Checkpoint references unknown files"));
        }
        for result in self.results.values() {
            validate_result(result)?;
        }
        Ok(())
    }
}

fn validate_result(result: &Value) -> io::Result<()> {
    let object = result
        .as_object()
        .ok_or_else(|| invalid("Invalid result"))?;
    if object.get("name").and_then(Value::as_str).is_none()
        || !matches!(
            object.get("status").and_then(Value::as_str),
            Some("success" | "error" | "skipped" | "needs-review")
        )
    {
        return Err(invalid("Invalid result name or status"));
    }
    Ok(())
}

fn retry_checkpoint_lock(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for attempt in 0..=4 {
        match action() {
            Ok(()) => return Ok(()),
            Err(error) => {
                let transient = error.kind() == io::ErrorKind::PermissionDenied
                    || error.kind() == io::ErrorKind::WouldBlock
                    || matches!(error.raw_os_error(), Some(32 | 33));
                if !transient || attempt == 4 {
                    return Err(error);
                }
                thread::sleep(Duration::from_millis(50 << attempt));
            }
        }
    }
    unreachable!()
}

fn valid_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, byte)| {
            if [8, 13, 18, 23].contains(&i) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// A single instance must own the checkpoint for a batch. Each mutation is
/// serialized, and success is returned only after the new snapshot is synced
/// and atomically replaces the old one. Run these operations on a worker thread.
enum Mutation {
    State {
        id: String,
        state: QueueState,
    },
    Result {
        id: String,
        result: Value,
        state: QueueState,
    },
}

struct PendingMutation {
    mutation: Mutation,
    complete: mpsc::Sender<io::Result<()>>,
}

#[derive(Default)]
struct QueueData {
    current: Option<Checkpoint>,
    pending: VecDeque<PendingMutation>,
    inflight: BTreeSet<String>,
    writer_running: bool,
}

pub struct QueueCheckpoint {
    path: PathBuf,
    data: Mutex<QueueData>,
    idle: Condvar,
    #[cfg(test)]
    snapshot_writes: AtomicU64,
}

impl QueueCheckpoint {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            data: Mutex::new(QueueData::default()),
            idle: Condvar::new(),
            #[cfg(test)]
            snapshot_writes: AtomicU64::new(0),
        }
    }

    pub fn read(&self) -> io::Result<Option<Checkpoint>> {
        match fs::read(&self.path) {
            Ok(bytes) => {
                let checkpoint: Checkpoint =
                    serde_json::from_slice(&bytes).map_err(|e| invalid(&e.to_string()))?;
                checkpoint.validate()?;
                Ok(Some(checkpoint))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Never replaces a prior snapshot, including invalid or interrupted ones.
    /// The caller must explicitly preserve/archive it before beginning another batch.
    pub fn begin(&self, checkpoint: Checkpoint) -> io::Result<()> {
        checkpoint.validate()?;
        if checkpoint
            .states
            .values()
            .any(|state| *state != QueueState::Pending)
        {
            return Err(invalid("A new batch must start with pending files"));
        }
        let mut data = self.wait_idle()?;
        match fs::symlink_metadata(&self.path) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Preserve the existing checkpoint before starting a new batch",
                ))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
        self.write_snapshot(&checkpoint, true)?;
        data.current = Some(checkpoint);
        Ok(())
    }

    /// Activations must be committed before encoding; failed writes leave both
    /// the disk snapshot and in-memory state at the last committed version.
    pub fn update(&self, apply: impl FnOnce(&mut Checkpoint) -> io::Result<()>) -> io::Result<()> {
        let mut data = self.wait_idle()?;
        let mut next = data
            .current
            .as_ref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No active checkpoint"))?
            .clone();
        apply(&mut next)?;
        next.validate()?;
        self.write_snapshot(&next, false)?;
        data.current = Some(next);
        Ok(())
    }

    /// Durably change an active file's planned output before a retry attempt.
    /// The caller must separately validate naming policy and hold publication
    /// authority; this operation never touches an output file.
    pub fn revise_active_output(
        &self,
        id: &str,
        previous: &std::path::Path,
        next: &std::path::Path,
    ) -> io::Result<()> {
        self.revise_active_output_inner(id, previous, next, false)
    }

    /// Atomically record a verified lossless-JPEG fallback plan before commit.
    pub(crate) fn revise_active_jpeg_fallback(
        &self,
        id: &str,
        previous: &std::path::Path,
        next: &std::path::Path,
    ) -> io::Result<()> {
        self.revise_active_output_inner(id, previous, next, true)
    }
    fn revise_active_output_inner(
        &self,
        id: &str,
        previous: &std::path::Path,
        next: &std::path::Path,
        fallback: bool,
    ) -> io::Result<()> {
        if !previous.is_absolute()
            || !next.is_absolute()
            || previous.parent() != next.parent()
            || previous == next
        {
            return Err(invalid("Invalid output retry path"));
        }
        let old = previous
            .to_str()
            .ok_or_else(|| invalid("Invalid output path"))?;
        let new = next
            .to_str()
            .ok_or_else(|| invalid("Invalid output path"))?;
        self.update(|checkpoint| {
            if checkpoint.states.get(id) != Some(&QueueState::Active) {
                return Err(invalid("Output retry requires an active file"));
            }
            let file = checkpoint
                .files
                .iter_mut()
                .find(|file| file.get("id").and_then(Value::as_str) == Some(id))
                .ok_or_else(|| invalid("Missing checkpoint file"))?;
            if file.get("plannedOutput").and_then(Value::as_str) != Some(old) {
                return Err(invalid("Planned output changed"));
            }
            if fallback && file.get("plannedEncoding").is_some() {
                return Err(invalid("Output encoding already selected"));
            }
            file["plannedOutput"] = Value::String(new.to_owned());
            if fallback {
                file["plannedEncoding"] = serde_json::json!({"kind":"jpeg-transcode", "effort":7});
            }
            Ok(())
        })
    }

    /// Queue a durable state change. Concurrent calls are combined into a single
    /// snapshot where possible; no caller proceeds until its snapshot is synced.
    pub fn set_state(&self, id: &str, state: QueueState) -> io::Result<()> {
        if state != QueueState::Active {
            return Err(invalid(
                "Only pending files can be activated with this method",
            ));
        }
        self.submit(Mutation::State {
            id: id.to_owned(),
            state,
        })
    }

    /// Persist a result and its terminal state together before acknowledging it.
    pub fn record_result(&self, id: &str, result: Value, state: QueueState) -> io::Result<()> {
        validate_result(&result)?;
        let status = result.get("status").and_then(Value::as_str);
        if !matches!(
            (state, status),
            (QueueState::Succeeded, Some("success"))
                | (QueueState::Failed, Some("error" | "needs-review"))
                | (QueueState::Skipped, Some("skipped"))
        ) {
            return Err(invalid("Result status and terminal queue state must agree"));
        }
        self.submit(Mutation::Result {
            id: id.to_owned(),
            result,
            state,
        })
    }

    fn wait_idle(&self) -> io::Result<std::sync::MutexGuard<'_, QueueData>> {
        let mut data = self
            .data
            .lock()
            .map_err(|_| io::Error::other("Checkpoint lock poisoned"))?;
        while data.writer_running {
            data = self
                .idle
                .wait(data)
                .map_err(|_| io::Error::other("Checkpoint lock poisoned"))?;
        }
        Ok(data)
    }

    fn submit(&self, mutation: Mutation) -> io::Result<()> {
        let (sender, receiver) = mpsc::channel();
        let mut data = self
            .data
            .lock()
            .map_err(|_| io::Error::other("Checkpoint lock poisoned"))?;
        let id = match &mutation {
            Mutation::State { id, .. } | Mutation::Result { id, .. } => id,
        };
        let expected = match &mutation {
            Mutation::State { .. } => QueueState::Pending,
            Mutation::Result { .. } => QueueState::Active,
        };
        if data
            .current
            .as_ref()
            .and_then(|current| current.states.get(id))
            != Some(&expected)
        {
            return Err(invalid("Checkpoint file is not in the required state"));
        }
        if !data.inflight.insert(id.clone()) {
            return Err(invalid(
                "A checkpoint update for this file is already in progress",
            ));
        }
        data.pending.push_back(PendingMutation {
            mutation,
            complete: sender,
        });
        let writer = !data.writer_running;
        if writer {
            data.writer_running = true;
        }
        drop(data);
        if writer {
            self.drain()?;
        }
        receiver
            .recv()
            .map_err(|_| io::Error::other("Checkpoint writer stopped"))?
    }

    fn drain(&self) -> io::Result<()> {
        loop {
            let (mut next, pending) = {
                let mut data = match self.data.lock() {
                    Ok(data) => data,
                    Err(poisoned) => {
                        self.abort_writer(poisoned.into_inner(), Vec::new());
                        return Err(io::Error::other("Checkpoint lock poisoned"));
                    }
                };
                if data.pending.is_empty() {
                    data.writer_running = false;
                    self.idle.notify_all();
                    return Ok(());
                }
                let Some(next) = data.current.clone() else {
                    self.abort_writer(data, Vec::new());
                    return Err(io::Error::other("No active checkpoint"));
                };
                (next, data.pending.drain(..).collect::<Vec<_>>())
            };
            for item in &pending {
                match &item.mutation {
                    Mutation::State { id, state } => {
                        next.states.insert(id.clone(), *state);
                    }
                    Mutation::Result { id, result, state } => {
                        next.states.insert(id.clone(), *state);
                        next.results.insert(id.clone(), result.clone());
                    }
                }
            }
            let outcome = next
                .validate()
                .and_then(|_| self.write_snapshot(&next, false));
            {
                let mut data = match self.data.lock() {
                    Ok(data) => data,
                    Err(poisoned) => {
                        self.abort_writer(poisoned.into_inner(), pending);
                        return Err(io::Error::other("Checkpoint lock poisoned"));
                    }
                };
                if outcome.is_ok() {
                    data.current = Some(next);
                }
                for item in &pending {
                    let id = match &item.mutation {
                        Mutation::State { id, .. } | Mutation::Result { id, .. } => id,
                    };
                    data.inflight.remove(id);
                }
            }
            for item in pending {
                let result = match &outcome {
                    Ok(()) => Ok(()),
                    Err(e) => Err(match e.raw_os_error() {
                        Some(code) => io::Error::from_raw_os_error(code),
                        None => io::Error::new(e.kind(), e.to_string()),
                    }),
                };
                let _ = item.complete.send(result);
            }
        }
    }

    // A poisoned lock or missing snapshot makes the writer unusable. Wake every
    // waiter with an error, including mutations already removed for writing.
    fn abort_writer(
        &self,
        mut data: std::sync::MutexGuard<'_, QueueData>,
        mut active: Vec<PendingMutation>,
    ) {
        active.extend(data.pending.drain(..));
        data.inflight.clear();
        data.writer_running = false;
        self.idle.notify_all();
        drop(data);
        for item in active {
            let _ = item
                .complete
                .send(Err(io::Error::other("Checkpoint writer stopped")));
        }
    }

    fn write_snapshot(&self, checkpoint: &Checkpoint, create: bool) -> io::Result<()> {
        #[cfg(test)]
        self.snapshot_writes.fetch_add(1, Ordering::Relaxed);
        let bytes = serde_json::to_vec(checkpoint).map_err(|e| invalid(&e.to_string()))?;
        let directory = self
            .path
            .parent()
            .ok_or_else(|| invalid("Checkpoint has no parent directory"))?;
        fs::create_dir_all(directory)?;
        // create_new ensures that only the exact temporary file created here is
        // eligible for cleanup, even after a process restart or name collision.
        let (temp, mut file) = loop {
            let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let mut name = self.path.as_os_str().to_os_string();
            name.push(format!(".{}.{}.tmp", std::process::id(), sequence));
            let temp = PathBuf::from(name);
            match OpenOptions::new().write(true).create_new(true).open(&temp) {
                Ok(file) => break (temp, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let outcome = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            if create {
                // Linking is an atomic create-new operation: unlike rename it cannot
                // replace a checkpoint created after the earlier existence check.
                retry_checkpoint_lock(|| fs::hard_link(&temp, &self.path))?;
                let _ = fs::remove_file(&temp);
                Ok(())
            } else {
                retry_checkpoint_lock(|| fs::rename(&temp, &self.path))
            }
        })();
        if outcome.is_err() {
            let _ = fs::remove_file(&temp);
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "00000000-0000-4000-8000-000000000001";
    fn fixture() -> Checkpoint {
        Checkpoint {
            version: 1,
            settings: json!({}),
            files: vec![json!({"id":ID,"path":"source.png"})],
            states: [(ID.into(), QueueState::Pending)].into(),
            modified: BTreeMap::new(),
            results: BTreeMap::new(),
            identities: BTreeMap::new(),
        }
    }
    fn directory() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "jxl-checkpoint-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        dir
    }
    #[test]
    fn active_output_retry_is_durable_and_compare_checked() {
        let dir = directory();
        let path = dir.join("queue.json");
        let store = QueueCheckpoint::new(path.clone());
        let first = dir.join("out.jxl");
        let second = dir.join("out (1).jxl");
        let third = dir.join("out (2).jxl");
        let mut initial = fixture();
        initial.files[0]["plannedOutput"] = json!(first);
        store.begin(initial).unwrap();
        assert!(store.revise_active_output(ID, &first, &second).is_err());
        store.set_state(ID, QueueState::Active).unwrap();
        store.revise_active_output(ID, &first, &second).unwrap();
        assert_eq!(
            QueueCheckpoint::new(path.clone())
                .read()
                .unwrap()
                .unwrap()
                .files[0]["plannedOutput"],
            json!(second)
        );
        assert!(store.revise_active_output(ID, &first, &third).is_err());
        assert!(store
            .revise_active_output(ID, &second, &dir.join("nested").join("x.jxl"))
            .is_err());
        assert_eq!(
            QueueCheckpoint::new(path.clone())
                .read()
                .unwrap()
                .unwrap()
                .files[0]["plannedOutput"],
            json!(second)
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn fallback_plan_and_collision_retry_are_durable() {
        let dir = directory();
        let path = dir.join("queue.json");
        let store = QueueCheckpoint::new(path.clone());
        let first = dir.join("photo [d1 e5].jxl");
        let fallback = dir.join("photo [JPEG transcode e7].jxl");
        let retry = dir.join("photo [JPEG transcode e7] (1).jxl");
        let mut initial = fixture();
        initial.files[0]["plannedOutput"] = json!(first);
        store.begin(initial).unwrap();
        assert!(store
            .revise_active_jpeg_fallback(ID, &first, &fallback)
            .is_err());
        store.set_state(ID, QueueState::Active).unwrap();
        store
            .revise_active_jpeg_fallback(ID, &first, &fallback)
            .unwrap();
        let saved = QueueCheckpoint::new(path.clone()).read().unwrap().unwrap();
        assert_eq!(saved.files[0]["plannedOutput"], json!(fallback));
        assert_eq!(
            saved.files[0]["plannedEncoding"],
            json!({"kind":"jpeg-transcode","effort":7})
        );
        assert!(store
            .revise_active_jpeg_fallback(ID, &fallback, &retry)
            .is_err());
        store.revise_active_output(ID, &fallback, &retry).unwrap();
        let saved = QueueCheckpoint::new(path.clone()).read().unwrap().unwrap();
        assert_eq!(saved.files[0]["plannedOutput"], json!(retry));
        assert_eq!(saved.files[0]["plannedEncoding"]["kind"], "jpeg-transcode");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn writer_failure_wakes_pending_callers_and_clears_running_flag() {
        let dir = directory();
        let store = QueueCheckpoint::new(dir.join("queue.json"));
        let (send, receive) = mpsc::channel();
        {
            let mut data = store.data.lock().unwrap();
            data.writer_running = true;
            data.inflight.insert(ID.into());
            data.pending.push_back(PendingMutation {
                mutation: Mutation::State {
                    id: ID.into(),
                    state: QueueState::Active,
                },
                complete: send,
            });
        }
        assert!(store.drain().is_err());
        assert!(receive
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap()
            .is_err());
        let data = store.data.lock().unwrap();
        assert!(!data.writer_running);
        assert!(data.inflight.is_empty());
        assert!(data.pending.is_empty());
        drop(data);
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn poisoned_writer_lock_wakes_pending_callers_and_fails_closed() {
        let dir = directory();
        let store = std::sync::Arc::new(QueueCheckpoint::new(dir.join("queue.json")));
        let (send, receive) = mpsc::channel();
        {
            let mut data = store.data.lock().unwrap();
            data.writer_running = true;
            data.inflight.insert(ID.into());
            data.pending.push_back(PendingMutation {
                mutation: Mutation::State {
                    id: ID.into(),
                    state: QueueState::Active,
                },
                complete: send,
            });
        }
        let poison_store = store.clone();
        assert!(std::thread::spawn(move || {
            let _guard = poison_store.data.lock().unwrap();
            panic!("simulate poisoned checkpoint lock");
        })
        .join()
        .is_err());
        assert!(store.drain().is_err());
        assert!(receive
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap()
            .is_err());
        let data = match store.data.lock() {
            Err(poisoned) => poisoned.into_inner(),
            Ok(_) => panic!("lock should remain poisoned"),
        };
        assert!(!data.writer_running);
        assert!(data.pending.is_empty());
        assert!(data.inflight.is_empty());
        drop(data);
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn active_and_completed_snapshots_survive_reopen() {
        let dir = directory();
        let path = dir.join("queue.json");
        let store = QueueCheckpoint::new(path.clone());
        store.begin(fixture()).unwrap();
        store
            .update(|c| {
                c.states.insert(ID.into(), QueueState::Active);
                Ok(())
            })
            .unwrap();
        assert_eq!(
            QueueCheckpoint::new(path.clone())
                .read()
                .unwrap()
                .unwrap()
                .states[ID],
            QueueState::Active
        );
        store
            .update(|c| {
                c.states.insert(ID.into(), QueueState::Succeeded);
                c.results
                    .insert(ID.into(), json!({"name":"source.png","status":"success"}));
                Ok(())
            })
            .unwrap();
        assert_eq!(
            QueueCheckpoint::new(path.clone())
                .read()
                .unwrap()
                .unwrap()
                .states[ID],
            QueueState::Succeeded
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn invalid_or_existing_snapshots_are_never_overwritten() {
        let dir = directory();
        let path = dir.join("queue.json");
        fs::write(&path, b"invalid").unwrap();
        let store = QueueCheckpoint::new(path.clone());
        assert!(store.read().is_err());
        assert!(store.begin(fixture()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"invalid");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn rejected_mutations_leave_committed_snapshot_unchanged() {
        let dir = directory();
        let path = dir.join("queue.json");
        let store = QueueCheckpoint::new(path.clone());
        store.begin(fixture()).unwrap();
        let before = fs::read(&path).unwrap();
        assert!(store
            .update(|c| {
                c.states.clear();
                Ok(())
            })
            .is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn concurrent_activations_and_results_are_durable_and_coalesced() {
        use std::sync::{Arc, Barrier};
        let dir = directory();
        let path = dir.join("queue.json");
        let mut checkpoint = fixture();
        checkpoint.files.clear();
        checkpoint.states.clear();
        let ids: Vec<String> = (0..2500)
            .map(|index| format!("00000000-0000-4000-8000-{index:012x}"))
            .collect();
        for id in &ids {
            checkpoint.files.push(json!({"id":id,"path":"source.png"}));
            checkpoint.states.insert(id.clone(), QueueState::Pending);
        }
        let store = Arc::new(QueueCheckpoint::new(path.clone()));
        store.begin(checkpoint).unwrap();
        let barrier = Arc::new(Barrier::new(32));
        let workers: Vec<_> = ids
            .iter()
            .take(32)
            .cloned()
            .map(|id| {
                let store = Arc::clone(&store);
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    barrier.wait();
                    store.set_state(&id, QueueState::Active).unwrap();
                    assert_eq!(
                        store.read().unwrap().unwrap().states[&id],
                        QueueState::Active
                    );
                    store
                        .record_result(
                            &id,
                            json!({"name":"source.png","status":"success"}),
                            QueueState::Succeeded,
                        )
                        .unwrap();
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        let saved = store.read().unwrap().unwrap();
        assert_eq!(
            saved
                .states
                .values()
                .filter(|state| **state == QueueState::Succeeded)
                .count(),
            32
        );
        assert_eq!(saved.results.len(), 32);
        assert_eq!(
            saved
                .states
                .values()
                .filter(|state| **state == QueueState::Pending)
                .count(),
            2468
        );
        assert!(
            store.snapshot_writes.load(Ordering::Relaxed) < 65,
            "updates should share snapshot writes"
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn rejects_out_of_order_or_mismatched_mutations_without_changing_snapshot() {
        let dir = directory();
        let path = dir.join("queue.json");
        let store = QueueCheckpoint::new(path.clone());
        store.begin(fixture()).unwrap();
        let before = fs::read(&path).unwrap();
        assert!(store
            .record_result(
                ID,
                json!({"name":"source.png","status":"success"}),
                QueueState::Succeeded
            )
            .is_err());
        assert!(store.set_state(ID, QueueState::Succeeded).is_err());
        assert!(store
            .set_state("00000000-0000-4000-8000-000000000099", QueueState::Active)
            .is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        store.set_state(ID, QueueState::Active).unwrap();
        let active = fs::read(&path).unwrap();
        assert!(store
            .record_result(
                ID,
                json!({"name":"source.png","status":"success"}),
                QueueState::Failed
            )
            .is_err());
        assert_eq!(fs::read(&path).unwrap(), active);
        store
            .record_result(
                ID,
                json!({"name":"source.png","status":"success"}),
                QueueState::Succeeded,
            )
            .unwrap();
        assert!(store.set_state(ID, QueueState::Active).is_err());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn concurrent_begin_never_replaces_a_winners_checkpoint() {
        use std::sync::{Arc, Barrier};
        let dir = directory();
        let path = dir.join("queue.json");
        let barrier = Arc::new(Barrier::new(2));
        let workers: Vec<_> = (0..2)
            .map(|index| {
                let store = QueueCheckpoint::new(path.clone());
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    let mut checkpoint = fixture();
                    checkpoint.settings = json!({"writer":index});
                    barrier.wait();
                    store.begin(checkpoint)
                })
            })
            .collect();
        let outcomes: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        assert_eq!(outcomes.iter().filter(|outcome| outcome.is_ok()).count(), 1);
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| outcome
                    .as_ref()
                    .is_err_and(|error| error.kind() == io::ErrorKind::AlreadyExists))
                .count(),
            1
        );
        let saved = QueueCheckpoint::new(path.clone()).read().unwrap().unwrap();
        assert!(saved.settings["writer"] == 0 || saved.settings["writer"] == 1);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn locked_coalesced_updates_never_acknowledge_or_damage_old_snapshot() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::{Arc, Barrier};
        let dir = directory();
        let path = dir.join("queue.json");
        let mut checkpoint = fixture();
        let ids: Vec<String> = (0..4)
            .map(|index| format!("00000000-0000-4000-8000-{index:012x}"))
            .collect();
        checkpoint.files = ids
            .iter()
            .map(|id| json!({"id":id,"path":"source.png"}))
            .collect();
        checkpoint.states = ids
            .iter()
            .map(|id| (id.clone(), QueueState::Pending))
            .collect();
        let store = Arc::new(QueueCheckpoint::new(path.clone()));
        store.begin(checkpoint).unwrap();
        let before = fs::read(&path).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let barrier = Arc::new(Barrier::new(ids.len()));
        let workers: Vec<_> = ids
            .iter()
            .cloned()
            .map(|id| {
                let store = Arc::clone(&store);
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    barrier.wait();
                    store.set_state(&id, QueueState::Active)
                })
            })
            .collect();
        for worker in workers {
            assert!(worker.join().unwrap().is_err());
        }
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        for id in &ids {
            store.set_state(id, QueueState::Active).unwrap();
        }
        assert!(store
            .read()
            .unwrap()
            .unwrap()
            .states
            .values()
            .all(|state| *state == QueueState::Active));
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn locked_checkpoint_is_preserved_and_can_be_retried() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = directory();
        let path = dir.join("queue.json");
        let store = QueueCheckpoint::new(path.clone());
        store.begin(fixture()).unwrap();
        let before = fs::read(&path).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(store
            .update(|c| {
                c.states.insert(ID.into(), QueueState::Active);
                Ok(())
            })
            .is_err());
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        store
            .update(|c| {
                c.states.insert(ID.into(), QueueState::Active);
                Ok(())
            })
            .unwrap();
        assert_eq!(
            store.read().unwrap().unwrap().states[ID],
            QueueState::Active
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
