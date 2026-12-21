//! DesktopApi-shaped adapter registered only with the experimental batch feature.
//! Tauri capability/origin enforcement and filesystem safety review must be
//! completed before exposing these commands in a production build.
//! The main-window label and top-level URL do not attest the invoking frame:
//! Tauri's ordinary command arguments do not expose a reliable main-frame flag.
use crate::{
    batch_coordinator::{self, BatchCoordinator, FileStatus, ProgressKind},
    batch_scheduler::{BatchEvent, JobPhase},
    drop_intake::{DropState, InputFile},
    settings::Settings,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::PathBuf,
    collections::{HashMap, VecDeque},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};
use tauri::{Emitter, State, WebviewWindow};

const MAX_BATCH_EVENTS: usize = 64;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApiBatchRequest {
    #[serde(default)]
    save_successful_for_later: bool,
    file_ids: Vec<String>,
    reviewed_source_paths: HashMap<String, String>,
    settings: Value,
    #[serde(default)]
    color_interpretations: Option<Value>,
    #[serde(default)]
    encoding_overrides: Option<Value>,
    #[serde(default)]
    exr_selections: Option<Value>,
    #[serde(default)]
    reviewed_source_identities: Option<Value>,
    #[serde(default)]
    iff_alpha_associations: Option<Value>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiSummary {
    worker_failed: bool,
    succeeded: usize,
    failed: usize,
    needs_review: usize,
    skipped: usize,
    cancelled: bool,
    input_bytes: u64,
    output_bytes: u64,
    elapsed_ms: u64,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "kebab-case")]
enum OriginalActionStatus {
    Blocked,
    Uncertain,
    Kept,
    Moved,
    Archived,
    Recycled,
    Deleted,
}
#[derive(Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
enum ConversionEvent {
    Preparing { completed: usize, total: usize },
    Started {
        total: usize,
    },
    JobStarted {
        file_id: String,
        name: String,
        source_path: PathBuf,
        phase: JobPhase,
        #[serde(skip_serializing_if = "Option::is_none")]
        started_at_ms: Option<u64>,
    },
    JobEnded {
        file_id: String,
    },
    Staging {
        completed: usize,
        total: usize,
    },
    Progress {
        completed: usize,
        total: usize,
    },
    File {
        file_id: String,
        name: String,
        source_path: PathBuf,
        status: &'static str,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_path: Option<PathBuf>,
        #[serde(skip_serializing_if = "Option::is_none")]
        input_bytes: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_bytes: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        review_issue: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        publication_id: Option<String>,
    },
    Warning {
        name: String,
        message: String,
    },
    OriginalActionResult {
        file_id: String,
        source_path: PathBuf,
        #[serde(skip_serializing_if = "Option::is_none")]
        publication_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_path: Option<PathBuf>,
        status: OriginalActionStatus,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        destination_path: Option<PathBuf>,
        #[serde(skip_serializing_if = "Option::is_none")]
        staging_path: Option<PathBuf>,
        can_move: bool,
    },
    OriginalMoved {
        file_id: String,
        old_path: PathBuf,
        new_path: PathBuf,
    },
    OriginalInvalidated {
        file_id: String,
    },
    PauseState {
        paused: bool,
    },
    Finished {
        summary: ApiSummary,
        #[serde(skip_serializing_if = "Option::is_none")]
        saved_for_later_ids: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        saved_for_later_error: Option<String>,
    },
    SessionInterrupted,
}

/// The sequence belongs to the backend process and orders snapshots against
/// events even when webview registration and command responses overlap.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SequencedEvent {
    batch_id: u64,
    session_sequence: u64,
    #[serde(flatten)]
    event: ConversionEvent,
}

#[derive(Default)]
struct RendererSession {
    save_successful_for_later: bool,
    batch_id: Option<u64>,
    sequence: u64,
    running: bool,
    paused: bool,
    cancelling: bool,
    interrupted: bool,
    files: Vec<InputFile>,
    latest: HashMap<String, SequencedEvent>,
    job_activity: HashMap<String, SequencedEvent>,
    warnings: VecDeque<SequencedEvent>,
    // At most one notice and one final result per queued background move.
    // Keep these across begin(), independently of the current batch's keys.
    background: VecDeque<SequencedEvent>,
}

impl RendererSession {
    fn begin(&mut self, id: u64, files: Vec<InputFile>) {
        self.batch_id = Some(id);
        self.running = true;
        self.paused = false;
        self.cancelling = false;
        self.interrupted = false;
        // Admission has drained these IDs and captured their current paths.
        // Replaying an older path notice could revoke a newly accepted row.
        // Publication-specific results still reconcile historical retry entries.
        let admitted: std::collections::HashSet<_> = files.iter().map(InputFile::id).collect();
        self.background.retain(|saved| match &saved.event {
            ConversionEvent::OriginalMoved { file_id, .. }
            | ConversionEvent::OriginalInvalidated { file_id } => !admitted.contains(file_id.as_str()),
            _ => true,
        });
        self.files = files;
        self.latest.clear();
        self.job_activity.clear();
        self.warnings.clear();
    }

    fn record(&mut self, id: u64, mut event: ConversionEvent) -> Option<SequencedEvent> {
        if self.batch_id != Some(id) { return None; }
        // Restoring a historical event must never recreate one-shot authority.
        // The live event below still carries its original flag; the stored copy
        // is sanitized separately.
        self.sequence = self.sequence.checked_add(1)?;
        let live = SequencedEvent { batch_id: id, session_sequence: self.sequence, event: event.clone() };
        if let ConversionEvent::OriginalActionResult { can_move, .. } = &mut event { *can_move = false; }
        let saved = SequencedEvent { event, ..live.clone() };
        let key = match &saved.event {
            ConversionEvent::Preparing { .. } => Some("preparing".to_owned()),
            ConversionEvent::Started { .. } => Some("started".to_owned()),
            ConversionEvent::Staging { .. } => Some("staging".to_owned()),
            ConversionEvent::Progress { .. } => Some("progress".to_owned()),
            ConversionEvent::JobStarted { file_id, .. } | ConversionEvent::JobEnded { file_id } => {
                // Keep the last transition until a terminal file event supersedes it.
                // A subscriber that reconnects during staging may have missed an end.
                self.job_activity.insert(file_id.clone(), saved);
                return Some(live);
            }
            ConversionEvent::File { file_id, .. } => {
                self.job_activity.remove(file_id);
                Some(format!("file:{file_id}"))
            }
            ConversionEvent::OriginalActionResult { file_id, .. } => Some(format!("action:{file_id}")),
            ConversionEvent::OriginalMoved { file_id, .. } => Some(format!("moved:{file_id}")),
            ConversionEvent::OriginalInvalidated { file_id } => Some(format!("invalidated:{file_id}")),
            ConversionEvent::PauseState { paused } => { self.paused = *paused; Some("pause".to_owned()) },
            ConversionEvent::Finished { .. } => { self.job_activity.clear(); self.running = false; self.paused = false; self.cancelling = false; Some("finished".to_owned()) },
            ConversionEvent::SessionInterrupted => { self.job_activity.clear(); self.running = false; self.interrupted = true; self.paused = false; self.cancelling = false; Some("interrupted".to_owned()) },
            ConversionEvent::Warning { .. } => None,
        };
        if let Some(key) = key { self.latest.insert(key, saved); }
        else { self.warnings.push_back(saved); if self.warnings.len() > 100 { self.warnings.pop_front(); } }
        Some(live)
    }

    #[cfg(windows)]
    fn record_background(&mut self, batch_id: u64, event: ConversionEvent) -> Option<SequencedEvent> {
        let live = if self.batch_id == Some(batch_id) {
            self.record(batch_id, event)?
        } else {
            self.sequence = self.sequence.checked_add(1)?;
            SequencedEvent { batch_id, session_sequence: self.sequence, event }
        };
        let mut saved = live.clone();
        if let ConversionEvent::OriginalActionResult { can_move, .. } = &mut saved.event {
            *can_move = false;
        }
        self.background.push_back(saved);
        if self.background.len() > 20_000 {
            self.background.pop_front();
        }
        Some(live)
    }

    fn events(&self) -> Vec<SequencedEvent> {
        // Current background updates are already coalesced in latest.
        let previous = self.background.iter().filter(|event| Some(event.batch_id) != self.batch_id);
        let mut events: Vec<_> = self.latest.values().chain(self.job_activity.values()).chain(self.warnings.iter()).chain(previous).cloned().collect();
        events.sort_unstable_by_key(|event| event.session_sequence);
        events
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RendererSessionRequest { file_ids: Vec<String> }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RendererSessionSnapshot {
    save_successful_for_later: bool,
    batch_id: Option<u64>,
    batch_file_ids: Vec<String>,
    sequence: u64,
    running: bool,
    paused: bool,
    cancelling: bool,
    interrupted: bool,
    files: Vec<InputFile>,
    events: Vec<SequencedEvent>,
}

fn merge_session_files<T: Clone>(
    requested: &[String],
    catalog_files: Vec<T>,
    batch_files: Vec<T>,
    running: bool,
    id: impl Fn(&T) -> &str,
) -> Vec<T> {
    let mut by_id: HashMap<String, T> = catalog_files.into_iter()
        .map(|file| (id(&file).to_owned(), file)).collect();
    for file in &batch_files {
        // Inactive snapshots may not resurrect a revoked catalog entry.
        if running || by_id.contains_key(id(file)) {
            by_id.insert(id(file).to_owned(), file.clone());
        }
    }
    let mut files = Vec::new();
    for key in requested {
        if let Some(file) = by_id.remove(key) { files.push(file); }
    }
    if running {
        for file in batch_files {
            if let Some(file) = by_id.remove(id(&file)) { files.push(file); }
        }
    }
    files
}
#[derive(Clone, Debug)]
struct FileEntry {
    id: String,
    name: String,
    path: PathBuf,
}
pub struct TrustedBatchPaths {
    pub checkpoint: PathBuf,
    pub journal: PathBuf,
    pub scratch_root: PathBuf,
    pub reference_decoder: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub inspector: PathBuf,
}
struct Active {
    id: u64,
    pause: Arc<Mutex<Option<bool>>>,
    _encoder_grant: Option<Arc<crate::encoder_grants::EncoderGrant>>,
    #[cfg(windows)]
    _registry_lease: Option<crate::recovered_registry::RegistryLease>,
    #[cfg(windows)]
    _admission_lease: crate::admission_lease::AdmissionLease,
}
pub struct BatchAdapter {
    catalog: Arc<DropState>,
    coordinator: Arc<BatchCoordinator>,
    paths: TrustedBatchPaths,
    active: Arc<Mutex<Option<Active>>>,
    session: Arc<Mutex<RendererSession>>,
}
impl BatchAdapter {
    #[cfg(all(windows, feature = "experimental-batch"))]
    pub(crate) fn converted_sources(&self, ids: &[String]) -> Result<HashMap<String, PathBuf>, String> {
        let session = self.session.lock().map_err(|_| "Batch session unavailable.")?;
        if session.running || !session.latest.contains_key("finished") {
            return Err("Wait for the batch to finish before saving files.".into());
        }
        ids.iter().map(|id| {
            match session.latest.get(&format!("file:{id}")).map(|saved| &saved.event) {
                Some(ConversionEvent::File { source_path, status: "success", .. }) =>
                    Ok((id.clone(), source_path.clone())),
                _ => Err("Only successful files from the last batch can be saved.".into()),
            }
        }).collect()
    }
    pub fn new(catalog: Arc<DropState>, paths: TrustedBatchPaths) -> Self {
        Self {
            catalog,
            coordinator: Arc::new(BatchCoordinator::default()),
            paths,
            active: Arc::new(Mutex::new(None)),
            session: Arc::new(Mutex::new(RendererSession::default())),
        }
    }
    #[cfg(windows)]
    pub(crate) fn retry_decoder(&self) -> PathBuf {
        self.paths.decoder.clone()
    }
    /// Private action coordination shares this exact batch gate and catalog.
    #[cfg(windows)]
    pub(crate) fn move_dependencies(&self) -> (Arc<BatchCoordinator>, Arc<DropState>, PathBuf) {
        (
            self.coordinator.clone(),
            self.catalog.clone(),
            self.paths.journal.clone(),
        )
    }
}
fn no_overrides(v: &Option<Value>, selected: &std::collections::HashSet<&str>) -> bool {
    v.as_ref().is_none_or(|v| {
        v.is_null()
            || v.as_object().is_some_and(|m| {
                m.len() <= selected.len()
                    && m.iter()
                        .all(|(id, value)| selected.contains(id.as_str()) && value.is_null())
            })
    })
}
#[cfg(windows)]
fn load_recovered_policy(
    root: &std::path::Path,
    _catalog: &DropState,
    _settings: &Settings,
) -> Result<Option<crate::recovered_registry::RegistryLease>, String> {
    match crate::recovered_registry::acquire_batch_lease(root) {
        Ok((lease, _, _)) => Ok(Some(lease)),
        Err(_) => Ok(None),
    }
}
fn validate_request(
    request: ApiBatchRequest,
    catalog: &DropState,
) -> Result<
    (
        Vec<String>,
        Settings,
        Vec<FileEntry>,
        crate::per_file_settings::Choices,
    ),
    String,
> {
    let selected: std::collections::HashSet<&str> =
        request.file_ids.iter().map(String::as_str).collect();
    if request.file_ids.is_empty()
        || request.file_ids.len() > 10_000
        || !no_overrides(&request.exr_selections, &selected)
    {
        return Err("Unsupported batch options.".into());
    }
    let mut choices = crate::per_file_settings::Choices::parse_maps(
        &request.file_ids,
        request.color_interpretations,
        request.encoding_overrides,
        request.exr_selections,
        request.reviewed_source_identities,
    )
    .map_err(|_| "Unsupported batch options.")?;
    if let Some(value) = request.iff_alpha_associations {
        choices.iff_alpha =
            serde_json::from_value(value).map_err(|_| "Unsupported batch options.")?;
        choices
            .validate(&request.file_ids)
            .map_err(|_| "Unsupported batch options.")?;
        for (id, alpha) in &choices.iff_alpha {
            if alpha.is_some()
                && choices
                    .identities
                    .get(id)
                    .and_then(|v| v.as_ref())
                    .is_none()
            {
                return Err(
                    "A reviewed source identity is required for each IFF alpha choice.".into(),
                );
            }
        }
    }
    for (id, color) in &choices.colors {
        if color.is_some()
            && choices
                .identities
                .get(id)
                .and_then(|v| v.as_ref())
                .is_none()
        {
            return Err("A reviewed source identity is required for each color choice.".into());
        }
    }
    for (id, override_value) in &choices.encoding {
        if override_value.is_some()
            && choices
                .identities
                .get(id)
                .and_then(|v| v.as_ref())
                .is_none()
        {
            return Err("A reviewed source identity is required for each encoding choice.".into());
        }
    }
    let settings = Settings::parse(request.settings).map_err(|_| "Invalid batch settings.")?;
    validate_batch_settings(&settings)?;
    if request.reviewed_source_paths.len() != request.file_ids.len() {
        return Err("Invalid file selection.".into());
    }
    let mut unique = std::collections::HashSet::new();
    let mut entries = Vec::new();
    for id in &request.file_ids {
        if uuid::Uuid::parse_str(id).is_err() || !unique.insert(id) {
            return Err("Invalid file selection.".into());
        }
        let path = catalog
            .resolve_id(id)
            .map_err(|_| "File selection is no longer authorized.")?;
        // The renderer supplies an expectation only. Never open a client path.
        let expected = request.reviewed_source_paths.get(id).ok_or("Invalid file selection.")?;
        if *expected != crate::drop_intake::display_path(&path) && expected.as_str() != path.to_string_lossy() {
            return Err("A selected original moved. Review the queue and start again.".into());
        }
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if choices.iff_alpha.get(id).and_then(|v| v.as_ref()).is_some() && ext != "iff" {
            return Err("IFF alpha choices require an IFF source.".into());
        }
        if !crate::input_validation::is_supported(&path) {
            return Err("A selected file format is not supported by the catalog.".into());
        }
        let name = path
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or("Invalid file name.")?
            .to_owned();
        entries.push(FileEntry {
            id: id.clone(),
            name,
            path,
        });
    }
    Ok((request.file_ids, settings, entries, choices))
}
fn validate_batch_settings(settings: &Settings) -> Result<(), String> {
    if crate::batch_service::PngBatchSettings::from_global_mixed(settings).is_ok() {
        return Ok(());
    }
    #[cfg(all(windows, feature = "experimental-original-actions"))]
    {
        crate::original_auto_move::AutomaticMovePolicy::from_settings_allow_archive(settings)
            .map_err(|_| "Enable original protection before choosing automatic original actions.")?;
        let mut normalized =
            serde_json::to_value(settings).map_err(|_| "Invalid batch settings.")?;
        normalized["originalAction"] = "keep".into();
        normalized["protectedOriginalAction"] = "keep".into();
        let normalized = Settings::parse(normalized).map_err(|_| "Invalid batch settings.")?;
        crate::batch_service::PngBatchSettings::from_global_mixed(&normalized)
            .map_err(|_| "These batch settings are not supported yet.")?;
        return Ok(());
    }
    #[cfg(not(all(windows, feature = "experimental-original-actions")))]
    {
        let value = serde_json::to_value(settings).map_err(|_| "Invalid batch settings.")?;
        if value["originalAction"] != "keep"
            || (value["protectOriginals"] == true && value["protectedOriginalAction"] != "keep")
        {
            return Err("Original-file actions are not yet available. Choose Keep originals and Keep in place for review, then start the batch again.".into());
        }
        Err("These batch settings are not supported yet.".into())
    }
}
pub(crate) fn trusted_url(label: &str, url: &tauri::Url) -> bool {
    if label != "main" || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    match (url.scheme(), url.host_str(), url.port()) {
        ("tauri", Some("localhost"), None) | ("http" | "https", Some("tauri.localhost"), None) => {
            true
        }
        ("http", Some("127.0.0.1"), Some(1420)) if cfg!(debug_assertions) => true,
        _ => false,
    }
}
pub(crate) fn validate_window(window: &WebviewWindow) -> Result<(), String> {
    let url = window.url().map_err(|_| "Untrusted window.")?;
    if !trusted_url(window.label(), &url) {
        return Err("Untrusted window.".into());
    }
    Ok(())
}

/// Read the current in-process batch and resolve only already-authorized IDs.
/// This command never registers paths, restores review authority, or starts work.
#[tauri::command]
pub async fn restore_renderer_session(
    window: WebviewWindow,
    state: State<'_, BatchAdapter>,
    request: RendererSessionRequest,
) -> Result<RendererSessionSnapshot, String> {
    validate_window(&window)?;
    let mut unique = std::collections::HashSet::new();
    if request.file_ids.len() > 10_000 || request.file_ids.iter().any(|id|
        uuid::Uuid::parse_str(id).is_err() || !unique.insert(id.clone())
    ) {
        return Err("Invalid file selection.".into());
    }
    let (save_successful_for_later, batch_id, sequence, running, paused, cancelling, interrupted, current_files, events) = {
        let session = state.session.lock().map_err(|_| "Batch session unavailable.")?;
        (session.save_successful_for_later, session.batch_id, session.sequence, session.running, session.paused,
         session.cancelling, session.interrupted, session.files.clone(), session.events())
    };
    // Do not let browser-provided IDs recreate, replace, or change catalog grants.
    // Metadata is only for display and is read off the async/UI thread.
    let batch_file_ids = current_files.iter().map(|file| file.id().to_owned()).collect();
    let catalog = state.catalog.clone();
    let ids = request.file_ids.clone();
    let catalog_files = tauri::async_runtime::spawn_blocking(move ||
        crate::drop_intake::snapshot_catalog_files(&catalog, &ids)
    ).await.map_err(|_| "File catalog unavailable.")??;
    let files = merge_session_files(&request.file_ids, catalog_files, current_files, running, InputFile::id);
    Ok(RendererSessionSnapshot { save_successful_for_later, batch_id, batch_file_ids, sequence, running, paused, cancelling,
        interrupted, files, events })
}

#[cfg(windows)]
fn preserve_previous_checkpoint(path: &std::path::Path) -> Result<(), String> {
    if !path.try_exists().map_err(|_| "The previous batch record is unavailable.")? {
        return Ok(());
    }
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let root = path.parent().ok_or("The batch record directory is unavailable.")?;
    for attempt in 0..=20 {
        let result = crate::source_identity::SourceSnapshot::capture(path, &cancel)
            .and_then(|snapshot| crate::checkpoint_archive::archive(root, &snapshot.identity, &cancel));
        match result {
            Ok(crate::checkpoint_archive::ArchiveOutcome::Archived(_)) => return Ok(()),
            Ok(crate::checkpoint_archive::ArchiveOutcome::NeedsReview(_)) if !path.exists() => return Ok(()),
            Ok(crate::checkpoint_archive::ArchiveOutcome::NeedsReview(_)) => return Err("The previous batch record is still in use. Close other instances and try again.".into()),
            Err(error) if matches!(error.raw_os_error(), Some(32 | 33)) && attempt < 20 => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(error) => {
                eprintln!("[JXL] Could not preserve previous batch record: {error}");
                return Err("The previous batch record could not be prepared. Close other instances and try again.".into());
            }
        }
    }
    unreachable!()
}
/// Only fixed, non-sensitive explanations may cross the renderer boundary.
pub(crate) fn safe_unsupported_message(message: &str) -> Option<&str> {
    if message == "Insufficient free disk space" {
        return Some("Insufficient free disk space. Free space on the source or output drive, then retry; the original was kept.");
    }
    if message == "Insufficient available memory" {
        return Some("Insufficient available memory. Close other applications or reduce parallel jobs, then retry; the original was kept.");
    }
    if let Some(extension) = message
        .strip_prefix("The .")
        .and_then(|s| s.strip_suffix(" format is not yet supported for conversion. Original kept."))
    {
        if !extension.is_empty()
            && extension.bytes().all(|b| b.is_ascii_alphanumeric())
            && crate::input_validation::is_supported(&std::path::PathBuf::from(format!(
                "input.{extension}"
            )))
        {
            return Some(message);
        }
    }
    match message {
        "The lossless comparison output already exists."
        | "JXL must be a still sRGB image with supported alpha and orientation"
        | "JXL dimensions could not be verified"
        | "JXL precision is unsupported"
        | "Explicit output depth must match source JXL precision"
        | "JXL samples exceed verification size limit"
        | "PNG has unsupported, duplicate or misplaced metadata"
        | "PNG exceeds the experimental size limit"
        | "PNG is incomplete"
        | "JFIF layout or metadata needs review"
        | "Source changed during conversion; original left untouched"
        | "Source was replaced during conversion; original left untouched"
        | "Staged output changed during conversion"
        | "Staged output was replaced during conversion"
        | "Output changed before timestamp update"
        | "Output changed during timestamp update"
        | "Output changed during timestamp preparation"
        | "Staged output changed after verification"
        | "Source changed since batch acceptance; original kept."
        | "Source could not be read; original kept."
        | "JXL output must be on the same drive as the source"
        | "JXL output must be on the same volume as the source"
        | "Staging requires a local drive"
        | "Staging requires an absolute local drive path"
        | "Temporary files could not be cleaned; review the Recovery tab."
        | "Re-encoded and lossless JPEG XL outputs were both larger than the original; original kept."
        | "The lossless JPEG transcode was larger than the original; original kept."
        | "Some JPEG metadata may not be preserved; original kept."
        | "Review the existing checkpoint first"
        | "Choose an sRGB interpretation before converting JFIF"
        | "Lossy JFIF settings are not supported"
        | "Per-file encoding settings are not supported for this format."
        | "These per-file JPEG encoding settings are not supported."
        | "BMP conversion does not yet support these output settings. Original kept."
        | "BMP layout or metadata is not supported; original kept."
        | "BMP currently requires assumed sRGB, distance 0–5, effort 1–9, 8-bit or auto depth and one thread"
        | "BMP/JFIF currently requires assumed sRGB, distance 0, effort 3, auto depth and one thread."
        | "JPEG transcode requires auto depth, effort 7 and one encoder thread."
        | "WebP currently requires assumed sRGB, distance 0–5, effort 1–9, 8-bit or auto depth and one thread"
        | "TIFF currently requires assumed sRGB, distance 0–5, effort 1–9, 8/16-bit or auto depth and one thread"
        | "TIFF requires distance 0–5, effort 1–9, 8/16-bit or auto depth and one thread"
        | "TIFF without an ICC profile requires the sRGB assumption"
        | "TIFF layout, alpha or metadata needs review"
        | "TIFF ICC profile is not an RGB image profile"
        | "Invalid TIFF ICC tag table"
        | "TIFF and JPEG XL ICC profiles differ"
        | "TGA currently requires assumed sRGB, distance 0–5, effort 1–9, 8-bit or auto depth and one thread"
        | "TGA layout, alpha or metadata needs review"
        | "GIF animation, transparency or metadata needs review"
        | "GIF currently requires assumed sRGB, distance 0–5, effort 1–9, 8-bit or auto depth and one thread"
        | "HEIC requires explicit sRGB, distance 0–5, effort 1–9, 8-bit or auto depth and one thread"
        | "Recovered files require Rename new, Keep originals, and protected originals set to Keep for review."
        | "This AVIF layout, color, alpha or precision is not supported; the original was kept."
        | "AVIF requires supported lossless or lossy settings, auto depth, one thread and default output naming."
        | "AVIF requires supported lossless or lossy settings, auto depth and one thread."
        | "AVIF custom output naming currently requires an 8-bit source; original kept."
        | "AVIF source precision does not match its output plan; original kept."
        | "These per-file encoding settings are not supported for PNG."
        | "This per-file color choice is not supported by the current encoder."
        | "Only sRGB IFF conversion is currently supported"
        | "IFF currently requires lossless modular, auto depth, effort 4 and one thread" => {
            Some(message)
        }
        _ => None,
    }
}
fn map_progress(
    progress: batch_coordinator::Progress,
    entries: &[FileEntry],
) -> Result<Vec<ConversionEvent>, ()> {
    Ok(match progress.kind {
        ProgressKind::Accepted => vec![],
        ProgressKind::Warning { name, message } => vec![ConversionEvent::Warning { name, message }],
        ProgressKind::Scheduler(BatchEvent::Preparing { completed, total }) => {
            vec![ConversionEvent::Preparing { completed, total }]
        }
        ProgressKind::Scheduler(BatchEvent::Started { total }) => {
            vec![ConversionEvent::Started { total }]
        }
        ProgressKind::Scheduler(BatchEvent::JobPhaseStarted { index, phase }) => {
            let file = entries.get(index).ok_or(())?;
            vec![ConversionEvent::JobStarted {
                file_id: file.id.clone(),
                name: file.name.clone(),
                source_path: file.path.clone(),
                phase,
                started_at_ms: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .and_then(|duration| u64::try_from(duration.as_millis()).ok()),
            }]
        }
        ProgressKind::Scheduler(BatchEvent::JobPhaseEnded { index }) => {
            let file = entries.get(index).ok_or(())?;
            vec![ConversionEvent::JobEnded { file_id: file.id.clone() }]
        }
        ProgressKind::Scheduler(BatchEvent::Staging { completed, total }) => {
            vec![ConversionEvent::Staging { completed, total }]
        }
        ProgressKind::Scheduler(BatchEvent::JobFinished {
            completed, total, ..
        }) => vec![ConversionEvent::Progress { completed, total }],
        ProgressKind::Scheduler(_) => vec![],
        ProgressKind::FileResult {
            index,
            status,
            output_path,
            input_bytes,
            output_bytes,
            error,
            review_issue,
            publication_id,
        } => {
            let file = entries.get(index).ok_or(())?;
            let (status, message) = match status {
                FileStatus::Succeeded => ("success", "Converted."),
                FileStatus::SucceededPixelLossless => ("success", "Pixel lossless was selected within the configured size limit."),
                FileStatus::SucceededJpegComparison => ("success", "Byte-exact JPEG transcode was selected within the configured size limit."),
                FileStatus::SucceededFallback => (
                    "success",
                    "Converted using lossless JPEG transcode fallback.",
                ),
                FileStatus::SucceededFallbackRetained => (
                    "success",
                    "Converted using lossless JPEG transcode fallback; temporary retained for recovery.",
                ),
                FileStatus::Skipped => ("skipped", "Output already exists."),
                FileStatus::Failed | FileStatus::Panicked => {
                    ("error", "Conversion failed; review diagnostics.")
                }
                FileStatus::Cancelled => ("cancelled", "Conversion cancelled."),
                FileStatus::NeedsReview => ("needs-review", "Review required before conversion."),
            };
            vec![ConversionEvent::File {
                file_id: file.id.clone(),
                name: file.name.clone(),
                source_path: file.path.clone(),
                status,
                message: if status == "needs-review" {
                    error.unwrap_or_else(|| message.into())
                } else if status == "skipped" {
                    error.as_deref().and_then(safe_unsupported_message).unwrap_or(message).into()
                } else if status == "error" {
                    let unsupported_format = file.path.extension().and_then(|v| v.to_str()).is_some_and(|ext| {
                        crate::input_validation::is_supported(&file.path)
                            && error.as_deref() == Some(format!("The .{ext} format is not yet supported for conversion. Original kept.").as_str())
                    });
                    if unsupported_format {
                        "This format is not yet supported. Original kept.".into()
                    } else {
                        error
                            .as_deref()
                            .and_then(safe_unsupported_message)
                            .unwrap_or(message)
                            .into()
                    }
                } else {
                    error.as_deref().and_then(safe_unsupported_message).unwrap_or(message).into()
                },
                output_path,
                input_bytes,
                output_bytes,
                review_issue,
                publication_id,
            }]
        }
        ProgressKind::OriginalAction {
            index,
            status,
            message,
            destination,
            can_move,
        } => {
            let entry = entries.get(index).ok_or(())?;
            let mut events = Vec::with_capacity(2);
            if status == "moved" {
                if let Some(new_path) = &destination {
                    events.push(ConversionEvent::OriginalMoved {
                        file_id: entry.id.clone(),
                        old_path: entry.path.clone(),
                        new_path: new_path.clone(),
                    });
                } else {
                    events.push(ConversionEvent::OriginalInvalidated {
                        file_id: entry.id.clone(),
                    });
                }
            } else if status == "invalidated" || status == "deleted" {
                events.push(ConversionEvent::OriginalInvalidated {
                    file_id: entry.id.clone(),
                });
            }
            if status != "invalidated" {
                let message = if status == "moved" && destination.is_none() {
                    "Original move location is unavailable. Review the recovery records.".into()
                } else {
                    message
                };
                let review_status = match status {
                    "review" => OriginalActionStatus::Blocked,
                    "kept" => OriginalActionStatus::Kept,
                    "moved" if destination.is_some() => OriginalActionStatus::Moved,
                    "moved" => OriginalActionStatus::Blocked,
                    "archived" => OriginalActionStatus::Archived,
                    "recycled" => OriginalActionStatus::Recycled,
                    "deleted" => OriginalActionStatus::Deleted,
                    _ => return Err(()),
                };
                let (destination_path, staging_path) = if status == "recycled" {
                    (None, destination)
                } else {
                    (destination, None)
                };
                events.push(ConversionEvent::OriginalActionResult {
                    file_id: entry.id.clone(),
                    source_path: entry.path.clone(),
                    publication_id: None,
                    output_path: None,
                    status: review_status,
                    message,
                    destination_path,
                    staging_path,
                    can_move,
                });
            }
            events
        }
        ProgressKind::Finished(summary) => {
            if summary.unmeasured_successes != 0 {
                return Err(());
            }
            let mut events = Vec::new();
            if let Some(error) = &summary.error {
                events.push(ConversionEvent::Warning {
                    name: "Batch".into(),
                    message: if error == "Review the existing checkpoint first" {
                        "The previous batch record could not be preserved automatically. Review it in the Recovery tab.".into()
                    } else {
                        safe_unsupported_message(error)
                            .unwrap_or("Batch could not complete. See the application console for the backend error.")
                            .into()
                    },
                });
            }
            events.push(ConversionEvent::Finished {
                saved_for_later_ids: None,
                saved_for_later_error: None,
                summary: ApiSummary {
                    worker_failed: summary.error.is_some(),
                    succeeded: summary.succeeded,
                    failed: summary.failed,
                    needs_review: summary.needs_review,
                    skipped: summary.skipped,
                    cancelled: summary.cancelled,
                    input_bytes: summary.input_bytes,
                    output_bytes: summary.output_bytes,
                    elapsed_ms: summary.elapsed_ms,
                },
            });
            events
        }
    })
}
fn collect_progress(
    first: batch_coordinator::Progress,
    receiver: &mpsc::Receiver<batch_coordinator::Progress>,
    id: u64,
    expected: &mut u64,
    entries: &[FileEntry],
    capacity: usize,
) -> Result<(Vec<ConversionEvent>, bool), ()> {
    let mut events = Vec::new();
    let mut pending = Some(first);
    let mut processed = 0;
    while let Some(item) = pending {
        if item.batch_id != id || item.sequence != *expected {
            return Err(());
        }
        *expected += 1;
        processed += 1;
        let terminal = matches!(item.kind, ProgressKind::Finished(_));
        events.extend(map_progress(item, entries)?);
        if terminal {
            return Ok((events, true));
        }
        if processed >= MAX_BATCH_EVENTS || events.len() + 2 > capacity {
            break;
        }
        pending = receiver.try_recv().ok();
    }
    Ok((events, false))
}

#[cfg(all(windows, feature = "experimental-original-actions"))]
fn archive_tool_path(request: &batch_coordinator::BatchRequest) -> std::io::Result<PathBuf> {
    Ok(request
        .decoder
        .parent()
        .ok_or_else(|| std::io::Error::other("Archive tool unavailable"))?
        .join("7za.exe"))
}

#[cfg(all(windows, feature = "experimental-original-actions"))]
fn start_experimental(
    coordinator: &Arc<BatchCoordinator>,
    request: batch_coordinator::BatchRequest,
    thumbnails: crate::thumbnail_commands::ThumbnailState,
) -> std::io::Result<(u64, mpsc::Receiver<batch_coordinator::Progress>)> {
    let settings = serde_json::to_value(&request.settings).map_err(std::io::Error::other)?;
    if settings["protectOriginals"] == true && settings["protectedOriginalAction"] == "archive" {
        let seven_zip = archive_tool_path(&request)?;
        coordinator.start_automatic_with_archives(request, thumbnails, seven_zip)
    } else if settings["originalAction"] != "keep"
        || (settings["protectOriginals"] == true && settings["protectedOriginalAction"] == "move")
    {
        coordinator.start_automatic(request, thumbnails)
    } else {
        coordinator.start(request)
    }
}

/// Advisory read only. Serialize checkpoint reads with archival and repeat at admission.
#[cfg(windows)]
#[tauri::command]
pub async fn output_publication_blocked(
    window: WebviewWindow,
    state: State<'_, BatchAdapter>,
) -> Result<bool, String> {
    validate_window(&window)?;
    let root = state.paths.checkpoint.parent()
        .ok_or("Recovery history directory is unavailable.")?.to_owned();
    let journal = state.paths.journal.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::unresolved_output_gate::publication_blocked(&root, &journal)
            .map_err(|_| "Recovery history is busy or unavailable. Try again.".to_owned())
    })
    .await
    .map_err(|_| "Unable to check output publication records.".to_owned())?
}

#[tauri::command]
pub async fn start_batch(
    window: WebviewWindow,
    state: State<'_, BatchAdapter>,
    thumbnails: State<'_, crate::thumbnail_commands::ThumbnailState>,
    grants: State<'_, crate::encoder_grants::EncoderGrants>,
    request: ApiBatchRequest,
) -> Result<(), String> {
    #[cfg(not(all(windows, feature = "experimental-original-actions")))]
    let _ = &thumbnails;
    validate_window(&window)?;
    #[cfg(windows)]
    let admission_lease = {
        let root = state
            .paths
            .checkpoint
            .parent()
            .ok_or("Recovery history directory is unavailable.")?
            .to_owned();
        tauri::async_runtime::spawn_blocking(move || crate::admission_lease::acquire_for_batch(&root))
            .await
            .map_err(|_| "Batch admission service unavailable.")?
            .map_err(|_| {
                "Another batch, recovery, or original action is active; try again after it finishes."
            })?
    };
    // Admission excludes new renames. Drain any worker before resolving the
    // reviewed paths, without holding a lock needed by its final notification.
    #[cfg(windows)]
    {
        let ids = &request.file_ids;
        if ids.is_empty() || ids.len() > 10_000 || ids.iter().any(|id| uuid::Uuid::parse_str(id).is_err()) {
            return Err("Invalid file selection.".into());
        }
        let ids = ids.clone();
        let coordinator = state.coordinator.clone();
        tauri::async_runtime::spawn_blocking(move || coordinator.background.cancel(Some(&ids)))
            .await.map_err(|_| "Could not stop pending original moves.")??;
    }
    let save_successful_for_later = request.save_successful_for_later;
    let (ids, settings, entries, choices) = validate_request(request, &state.catalog)?;
    let snapshot_catalog = state.catalog.clone();
    let snapshot_ids = ids.clone();
    let session_files = tauri::async_runtime::spawn_blocking(move ||
        crate::drop_intake::snapshot_catalog_files(&snapshot_catalog, &snapshot_ids)
    ).await.map_err(|_| "File catalog unavailable.")??;
    if session_files.len() != ids.len() {
        return Err("File selection is no longer authorized.".into());
    }
    #[cfg(windows)]
    if let Err(error) = crate::output_transaction::cleanup_abandoned(&state.paths.journal, &admission_lease) {
        eprintln!("[JXL] Abandoned temporary cleanup deferred: {error}");
    }
    #[cfg(windows)]
    let registry_lease = load_recovered_policy(
        state
            .paths
            .checkpoint
            .parent()
            .ok_or("Recovery history directory is unavailable.")?,
        &state.catalog,
        &settings,
    )?;
    let (encoder, encoder_grant) =
        crate::encoder_binding::resolve(&settings, &state.paths.encoder, &grants)?;
    let mut active = state
        .active
        .lock()
        .map_err(|_| "Batch service unavailable.")?;
    if active.is_some() {
        return Err("A batch is already active.".into());
    }
    // Acquire before starting: a poisoned snapshot lock must not leave an
    // untracked worker running.
    let mut session = state.session.lock().map_err(|_| "Batch session unavailable.")?;
    #[cfg(windows)]
    preserve_previous_checkpoint(&state.paths.checkpoint)?;
    let batch_request = batch_coordinator::BatchRequest {
        catalog: state.catalog.clone(),
        ids,
        settings,
        choices,
        checkpoint: state.paths.checkpoint.clone(),
        journal: state.paths.journal.clone(),
        scratch_root: state.paths.scratch_root.clone(),
        reference_decoder: state.paths.reference_decoder.clone(),
        encoder,
        decoder: state.paths.decoder.clone(),
        inspector: state.paths.inspector.clone(),
    };
    #[cfg(all(windows, feature = "experimental-original-actions"))]
    let started = start_experimental(
        &state.coordinator,
        batch_request,
        thumbnails.inner().clone(),
    );
    #[cfg(not(all(windows, feature = "experimental-original-actions")))]
    let started = state.coordinator.start(batch_request);
    let (id, progress) =
        started.map_err(|_| "Batch could not start safely; review diagnostics.")?;
    session.begin(id, session_files);
    session.save_successful_for_later = save_successful_for_later;
    drop(session);
    let pause = Arc::new(Mutex::new(None));
    *active = Some(Active {
        id,
        pause: pause.clone(),
        _encoder_grant: encoder_grant,
        #[cfg(windows)]
        _registry_lease: registry_lease,
        #[cfg(windows)]
        _admission_lease: admission_lease,
    });
    let coordinator = state.coordinator.clone();
    let active_state = state.active.clone();
    let session_state = state.session.clone();
    #[cfg(all(windows, feature = "experimental-batch"))]
    let saved_queue = (state.catalog.clone(), state.paths.checkpoint.clone());
    #[cfg(windows)]
    let background = (
        crate::original_move_coordinator::MoveRuntime::from_batch_adapter(&state, thumbnails.inner().clone()),
        state.paths.journal.clone(), state.retry_decoder(),
    );
    let spawn = thread::Builder::new()
        .name("jxl-batch-events".into())
        .spawn(move || {
            let mut expected = 0u64;
            let mut done = false;
            #[cfg(windows)]
            let mut completed = false;
            while !done {
                let mut batch = Vec::with_capacity(MAX_BATCH_EVENTS);
                if let Ok(mut pending) = pause.lock() {
                    if let Some(paused) = pending.take() {
                        batch.push(ConversionEvent::PauseState { paused });
                    }
                }
                if batch.len() + 2 <= MAX_BATCH_EVENTS {
                    match progress.recv_timeout(Duration::from_millis(20)) {
                        Ok(first) => {
                            match collect_progress(
                                first,
                                &progress,
                                id,
                                &mut expected,
                                &entries,
                                MAX_BATCH_EVENTS - batch.len(),
                            ) {
                                Ok((events, terminal)) => {
                                    batch.extend(events);
                                    done = terminal;
                                }
                                Err(()) => {
                                    let _ = coordinator.cancel(id);
                                    done = true;
                                }
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            done = true;
                        }
                    }
                }
                if validate_window(&window).is_err() {
                    let _ = coordinator.cancel(id);
                    break;
                }
                for event in batch {
                    // The active batch still owns its admission lease. Commit
                    // before Finished can be observed, even across a UI reload.
                    #[cfg(all(windows, feature = "experimental-batch"))]
                    let event = if save_successful_for_later {
                        save_at_completion(event, &session_state, &saved_queue.0, &saved_queue.1)
                    } else { event };
                    let event = match session_state.lock().ok().and_then(|mut session| session.record(id, event)) {
                        Some(event) => event,
                        None => { let _ = coordinator.cancel(id); done = true; break; }
                    };
                    #[cfg(windows)]
                    let finished = matches!(&event.event, ConversionEvent::Finished { summary, .. } if !summary.cancelled && !summary.worker_failed);
                    if window.emit("conversion-event", event).is_err() {
                        let _ = coordinator.cancel(id);
                        done = true;
                        break;
                    }
                    #[cfg(windows)]
                    if finished { completed = true; }
                }
            }
            // Drain off the UI thread. This also prevents overlap while a closed or
            // navigated window is being disconnected.
            let _drained = coordinator.drain(id).is_ok();
            let interrupted = session_state.lock().ok().and_then(|mut session| {
                if session.batch_id == Some(id) && session.running {
                    session.record(id, ConversionEvent::SessionInterrupted)
                } else { None }
            });
            if let Some(event) = interrupted { let _ = window.emit("conversion-event", event); }
            if let Ok(mut current) = active_state.lock() {
                if current.as_ref().is_some_and(|a| a.id == id) {
                    *current = None;
                }
            }
            #[cfg(windows)]
            if coordinator.background.finish_batch(id, completed && _drained) {
                use crate::original_auto_move::background::Worker;
                let (runtime, journal, decoder) = background;
                coordinator.background.run(
                    Worker { coordinator: &coordinator, runtime: &runtime, journal: &journal, decoder: &decoder },
                    || validate_window(&window).is_ok(),
                    |batch, update| emit_background(&window, &session_state, batch, update),
                );
            }
        });
    if spawn.is_err() {
        let _ = state.coordinator.cancel(id);
        if let Ok(mut session) = state.session.lock() {
            let _ = session.record(id, ConversionEvent::SessionInterrupted);
        }
        // Retain the encoder pin while the cancelled worker may still be
        // exiting. With no event worker available the user must restart.
        return Err("Batch event service unavailable; restart the application.".into());
    }
    Ok(())
}

#[cfg(all(windows, feature = "experimental-batch"))]
fn save_at_completion(
    mut event: ConversionEvent,
    session: &Mutex<RendererSession>,
    catalog: &DropState,
    checkpoint: &std::path::Path,
) -> ConversionEvent {
    if let ConversionEvent::Finished { saved_for_later_ids, saved_for_later_error, .. } = &mut event {
        match persist_successes(session, catalog, checkpoint) {
            Ok(ids) => *saved_for_later_ids = Some(ids),
            Err(error) => *saved_for_later_error = Some(error),
        }
    }
    event
}

#[cfg(all(windows, feature = "experimental-batch"))]
fn persist_successes(
    session: &Mutex<RendererSession>,
    catalog: &DropState,
    checkpoint: &std::path::Path,
) -> Result<Vec<String>, String> {
    let sources: HashMap<_, _> = session.lock().map_err(|_| "Batch session unavailable.")?
        .latest.values().filter_map(|saved| match &saved.event {
            ConversionEvent::File { file_id, source_path, status: "success", .. } =>
                Some((file_id.clone(), source_path.clone())),
            _ => None,
        }).collect();
    let mut ids: Vec<_> = sources.keys().cloned().collect();
    ids.sort_unstable();
    if !ids.is_empty() {
        let root = checkpoint.parent().ok_or("Saved queue directory unavailable.")?;
        crate::saved_for_later::save(root, catalog, ids.clone(), sources)?;
    }
    Ok(ids)
}

#[cfg(windows)]
fn emit_background(window: &WebviewWindow, session: &Mutex<RendererSession>, batch: u64,
    update: crate::original_auto_move::background::Update) {
    let event = background_event(update);
    let sequenced = session.lock().ok().and_then(|mut state| state.record_background(batch, event));
    if let Some(live) = sequenced { let _ = window.emit("conversion-event", live); }
}

#[cfg(windows)]
fn background_event(update: crate::original_auto_move::background::Update) -> ConversionEvent {
    use crate::original_auto_move::background::Update;
    use crate::original_move_coordinator::MoveNotice;
    match update {
        Update::Notice(MoveNotice::Warning {name, message}) => ConversionEvent::Warning {name, message},
        Update::Notice(MoveNotice::Moved {file_id, old_path, new_path}) =>
            ConversionEvent::OriginalMoved {file_id, old_path, new_path},
        Update::Notice(MoveNotice::Invalidated {file_id}) =>
            ConversionEvent::OriginalInvalidated {file_id},
        Update::Result(review) => ConversionEvent::OriginalActionResult {
            file_id: review.file_id, source_path: review.source_path,
            publication_id: review.publication_id, output_path: Some(review.output_path),
            status: match review.status {
                "moved" => OriginalActionStatus::Moved,
                "uncertain" => OriginalActionStatus::Uncertain,
                _ => OriginalActionStatus::Blocked,
            },
            message: review.message, destination_path: review.destination_path, staging_path: None, can_move: false,
        },
    }
}

#[tauri::command]
pub async fn cancel_background_moves(
    window: WebviewWindow, state: State<'_, BatchAdapter>, file_ids: Option<Vec<String>>,
) -> Result<(), String> {
    validate_window(&window)?;
    if file_ids.as_ref().is_some_and(|ids| ids.is_empty() || ids.len() > 10000 ||
        ids.iter().any(|id| !uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == *id))) {
        return Err("Invalid move cancellation selection.".into());
    }
    #[cfg(windows)]
    {
        let coordinator = state.coordinator.clone();
        tauri::async_runtime::spawn_blocking(move || coordinator.background.cancel(file_ids.as_deref()))
            .await.map_err(|_| "Could not stop pending moves.")??;
    }
    Ok(())
}

#[tauri::command]
pub async fn cancel_batch(window: WebviewWindow, state: State<'_, BatchAdapter>) -> Result<(), String> {
    validate_window(&window)?;
    let active = state.active.clone();
    let coordinator = state.coordinator.clone();
    let session = state.session.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let current = active.lock().map_err(|_| "Batch service unavailable.".to_owned())?.as_ref().map(|job| job.id);
        let batch_result = if let Some(id) = current {
            let result = coordinator.cancel(id).map_err(|_| "Batch could not be stopped.".to_owned());
            if result.is_ok() {
                if let Ok(mut session) = session.lock() {
                    if session.batch_id == Some(id) { session.cancelling = true; }
                }
            }
            result
        } else { Ok(()) };
        #[cfg(windows)]
        coordinator.background.cancel(None)?;
        batch_result
    }).await.map_err(|_| "Batch cancellation failed.")?
}
#[tauri::command]
pub fn pause_batch(
    window: WebviewWindow,
    state: State<'_, BatchAdapter>,
    paused: bool,
) -> Result<(), String> {
    validate_window(&window)?;
    let active = state
        .active
        .lock()
        .map_err(|_| "Batch service unavailable.")?;
    let job = active.as_ref().ok_or("No active batch.")?;
    state
        .coordinator
        .set_paused(job.id, paused)
        .map_err(|_| "Batch could not be paused.")?;
    if let Ok(mut session) = state.session.lock() {
        if session.batch_id == Some(job.id) { session.paused = paused; }
    }
    *job.pause
        .lock()
        .map_err(|_| "Batch event service unavailable.")? = Some(paused);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn renderer_snapshot_does_not_resurrect_cleared_or_invalidated_files() {
        use super::merge_session_files;
        #[derive(Clone, Debug, PartialEq, Eq)]
        struct Entry { id: &'static str, origin: &'static str }
        fn id(entry: &Entry) -> &str { entry.id }
        let batch = vec![Entry { id: "kept", origin: "batch" }, Entry { id: "invalid", origin: "batch" }];
        let catalog = vec![Entry { id: "kept", origin: "catalog" }, Entry { id: "extra", origin: "catalog" }];
        let requested = vec!["extra".into(), "invalid".into(), "kept".into()];

        // A completed batch uses the user's current queue, and cannot revive a
        // catalog entry invalidated by a move or deletion.
        assert_eq!(merge_session_files(&requested, catalog.clone(), batch.clone(), false, id), vec![
            Entry { id: "extra", origin: "catalog" }, Entry { id: "kept", origin: "batch" },
        ]);
        assert!(merge_session_files(&[], catalog.clone(), batch.clone(), false, id).is_empty());

        // A running batch retains its admission-time paths and rows, even if
        // browser storage is missing or an original is being relocated.
        assert_eq!(merge_session_files(&[], catalog, batch, true, id), vec![
            Entry { id: "kept", origin: "batch" }, Entry { id: "invalid", origin: "batch" },
        ]);
    }
    #[test]
    #[cfg(windows)]
    fn earlier_background_move_advances_watermark_without_overwriting_new_batch() {
        let mut session = RendererSession::default();
        session.begin(9, vec![]);
        let event = session.record_background(7, ConversionEvent::OriginalInvalidated {file_id: "old".into()}).unwrap();
        assert_eq!(event.batch_id, 7);
        assert_eq!(event.session_sequence, 1);
        assert_eq!(session.events()[0].batch_id, 7);
        let next = session.record(9, ConversionEvent::Started {total: 1}).unwrap();
        assert_eq!(next.session_sequence, 2);
        assert_eq!(session.events().len(), 2);
        assert_eq!(session.events()[1].batch_id, 9);
        assert!(session.running);
    }

    #[test]
    #[cfg(windows)]
    fn readmission_supersedes_only_the_selected_files_old_path_notices() {
        let catalog = DropState::default();
        let root = std::env::temp_dir().join(format!("session-path-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("current.png");
        std::fs::write(&path, b"fixture").unwrap();
        let intake = crate::drop_intake::build_result(crate::catalog::discover(&[path], &[]), &catalog).unwrap();
        let id = serde_json::to_value(intake).unwrap()["files"][0]["id"].as_str().unwrap().to_owned();
        let files = crate::drop_intake::snapshot_catalog_files(&catalog, &[id.clone()]).unwrap();
        let mut session = RendererSession::default();
        session.begin(1, vec![]);
        for file_id in [id, "other".into()] {
            session.record_background(1, ConversionEvent::OriginalMoved {
                file_id, old_path: "old.png".into(), new_path: "previous.png".into(),
            }).unwrap();
        }
        session.begin(2, files);
        let events = session.events();
        assert_eq!(events.len(), 1);
        assert_eq!(serde_json::to_value(&events[0]).unwrap()["fileId"], "other");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn background_results_survive_rollover_without_replacing_new_publication() {
        use crate::original_action_retry::RetryReview;
        use crate::original_auto_move::background::Update;
        let mut session = RendererSession::default();
        session.begin(7, vec![]);
        let mut review = RetryReview::unavailable("old");
        review.file_id = "same".into();
        review.publication_id = Some("old".into());
        review.output_path = "same.jxl".into();
        review.status = "uncertain";
        session.record_background(7, background_event(Update::Result(review))).unwrap();
        assert_eq!(session.events().len(), 1);
        session.begin(9, vec![]);
        let progress = batch_coordinator::Progress {
            batch_id: 9, sequence: 0,
            kind: ProgressKind::FileResult {
                index: 0, status: FileStatus::Succeeded, error: None,
                output_path: Some("same.jxl".into()), input_bytes: Some(10),
                output_bytes: Some(5), publication_id: Some("new".into()), review_issue: None,
            },
        };
        let entry = FileEntry { id: "same".into(), name: "same.png".into(), path: "same.png".into() };
        session.record(9, map_progress(progress, &[entry]).unwrap().remove(0)).unwrap();
        let events = serde_json::to_value(session.events()).unwrap();
        assert_eq!(events[0]["publicationId"], "old");
        assert_eq!(events[0]["outputPath"], "same.jxl");
        assert_eq!(events[0]["status"], "uncertain");
        assert_eq!(events[0]["canMove"], false);
        assert_eq!(events[1]["publicationId"], "new");
        assert_eq!(events[1]["status"], "success");
        assert_eq!(events[1]["sessionSequence"], session.sequence);
    }

    #[test]
    fn renderer_session_sequences_and_coalesces_without_recreating_move_authority() {
        use super::*;
        let mut session = RendererSession::default();
        session.begin(7, vec![]);
        assert!(session.record(6, ConversionEvent::Started { total: 1 }).is_none());
        let first = session.record(7, ConversionEvent::Started { total: 1 }).unwrap();
        let _old = session.record(7, ConversionEvent::Progress { completed: 0, total: 1 }).unwrap();
        let progress = session.record(7, ConversionEvent::Progress { completed: 1, total: 1 }).unwrap();
        let live = session.record(7, ConversionEvent::OriginalActionResult {
            file_id: "file".into(), source_path: PathBuf::from("source"),
            publication_id: None, output_path: None,
            status: OriginalActionStatus::Blocked, message: "Review".into(),
            destination_path: None, staging_path: None, can_move: true,
        }).unwrap();
        assert_eq!(serde_json::to_value(&live).unwrap()["canMove"], true);
        let events = session.events();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].session_sequence, first.session_sequence);
        assert_eq!(events[1].session_sequence, progress.session_sequence);
        assert_eq!(serde_json::to_value(&events[2]).unwrap()["canMove"], false);
        assert_eq!(serde_json::to_value(&events[2]).unwrap()["type"], "original-action-result");
        assert!(session.running);
        session.record(7, ConversionEvent::SessionInterrupted).unwrap();
        assert!(!session.running && session.interrupted);
        let sequence = session.sequence;
        session.begin(8, vec![]);
        let next = session.record(8, ConversionEvent::Started { total: 2 }).unwrap();
        assert!(next.session_sequence > sequence);
        assert_eq!(session.events().len(), 1);
        assert!(!session.interrupted);
    }

    #[test]
    fn renderer_session_replays_latest_activity_for_parallel_jobs() {
        use super::*;
        let entries: Vec<_> = ["a", "b"].into_iter().map(|id| FileEntry {
            id: id.into(),
            name: format!("{id}.png"),
            path: PathBuf::from(format!("{id}.png")),
        }).collect();
        let mut session = RendererSession::default();
        session.begin(7, vec![]);
        let record = |session: &mut RendererSession, event| {
            let sequence = session.sequence;
            let events = map_progress(batch_coordinator::Progress {
                batch_id: 7,
                sequence,
                kind: ProgressKind::Scheduler(event),
            }, &entries).unwrap();
            assert_eq!(events.len(), 1);
            for event in events {
                session.record(7, event).unwrap();
            }
        };
        for index in 0..2 {
            record(&mut session, BatchEvent::JobPhaseStarted { index, phase: JobPhase::Staging });
        }
        let events = serde_json::to_value(session.events()).unwrap();
        assert_eq!(events[0]["type"], "job-started");
        assert_eq!(events[0]["fileId"], "a");
        assert_eq!(events[0]["name"], "a.png");
        assert!(events[0]["startedAtMs"].as_u64().is_some());
        assert_eq!(events[1]["sourcePath"], "b.png");
        assert_eq!(events[1]["phase"], "staging");

        record(&mut session, BatchEvent::JobPhaseEnded { index: 1 });
        let events = serde_json::to_value(session.events()).unwrap();
        assert_eq!(events[0]["fileId"], "a");
        assert_eq!(events[1]["type"], "job-ended");
        assert_eq!(events[1]["fileId"], "b");

        record(&mut session, BatchEvent::JobPhaseStarted { index: 1, phase: JobPhase::Publishing });
        let events = serde_json::to_value(session.events()).unwrap();
        assert_eq!(events[1]["phase"], "publishing");
        session.record(7, ConversionEvent::SessionInterrupted).unwrap();
        assert_eq!(session.events().len(), 1);
        assert!(session.job_activity.is_empty());
    }

    #[test]
    fn batch_failure_is_included_in_the_serialized_summary() {
        let summary = super::ApiSummary {
            worker_failed: true, succeeded: 0, failed: 0, needs_review: 0, skipped: 0,
            cancelled: false, input_bytes: 0, output_bytes: 0, elapsed_ms: 0,
        };
        assert_eq!(serde_json::to_value(summary).unwrap()["workerFailed"], true);
    }

    #[test]
    fn renderer_session_bounds_warnings_and_keeps_terminal_state() {
        use super::*;
        let mut session = RendererSession::default();
        session.begin(1, vec![]);
        for i in 0..105 {
            session.record(1, ConversionEvent::Warning { name: i.to_string(), message: "warning".into() }).unwrap();
        }
        session.record(1, ConversionEvent::Finished { saved_for_later_ids: None, saved_for_later_error: None, summary: ApiSummary {
            worker_failed: false,
            succeeded: 0, failed: 0, needs_review: 0, skipped: 0, cancelled: false,
            input_bytes: 0, output_bytes: 0, elapsed_ms: 0,
        }}).unwrap();
        let events = session.events();
        assert_eq!(events.len(), 101);
        assert!(events.windows(2).all(|pair| pair[0].session_sequence < pair[1].session_sequence));
        assert!(matches!(events.last().unwrap().event, ConversionEvent::Finished { .. }));
        assert!(!session.running && !session.interrupted);
    }
    #[cfg(windows)]
    #[test]
    fn starting_new_batch_preserves_previous_checkpoint() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("jxl-auto-archive-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let path = root.join("batch-queue.json");
        let bytes = serde_json::to_vec(&serde_json::json!({"version":1,"settings":crate::settings::Settings::defaults("",4),"files":[],"states":{},"modified":{}})).unwrap();
        fs::write(&path, &bytes).unwrap();
        super::preserve_previous_checkpoint(&path).unwrap();
        assert!(!path.exists());
        let archive = fs::read_dir(&root).unwrap().next().unwrap().unwrap().path();
        assert_eq!(fs::read(archive).unwrap(), bytes);
        fs::write(&path, b"invalid checkpoint").unwrap();
        super::preserve_previous_checkpoint(&path).unwrap();
        assert!(!path.exists());
        assert!(fs::read_dir(&root).unwrap().any(|entry|
            fs::read(entry.unwrap().path()).unwrap() == b"invalid checkpoint"));
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn missing_or_corrupt_recovery_registry_does_not_block_new_batches() {
        use super::*;
        let root =
            std::env::temp_dir().join(format!("jxl-policy-registry-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let catalog = DropState::default();
        let mut raw = serde_json::to_value(Settings::defaults("encoder", 4)).unwrap();
        raw["existingAction"] = "rename-new".into();
        raw["originalAction"] = "keep".into();
        raw["protectOriginals"] = true.into();
        raw["protectedOriginalAction"] = "keep".into();
        let safe = Settings::parse(raw.clone()).unwrap();
        assert!(load_recovered_policy(&root, &catalog, &safe).is_ok());
        raw["originalAction"] = "move".into();
        let unsafe_settings = Settings::parse(raw).unwrap();
        assert!(load_recovered_policy(&root, &catalog, &unsafe_settings).is_ok());
        crate::recovered_registry::initialize(&root).unwrap();
        assert!(load_recovered_policy(&root, &catalog, &unsafe_settings).is_ok());
        std::fs::write(root.join("recovered-provenance-v1"), b"interrupted").unwrap();
        assert!(load_recovered_policy(&root, &catalog, &unsafe_settings).is_ok());
        assert!(load_recovered_policy(&root, &catalog, &safe).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn old_recovered_identities_do_not_restrict_a_new_batch() {
        use super::*;
        let root =
            std::env::temp_dir().join(format!("jxl-policy-restart-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        crate::recovered_registry::initialize(&root).unwrap();
        let source = root.join("source.png");
        let alias = root.join("alias.png");
        std::fs::write(&source, b"owned source").unwrap();
        std::fs::hard_link(&source, &alias).unwrap();
        let identity = crate::source_identity::SourceSnapshot::capture(
            &source,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap()
        .identity;
        crate::recovered_registry::append(&root, &identity).unwrap();
        let catalog = DropState::default();
        let mut raw = serde_json::to_value(Settings::defaults("encoder", 4)).unwrap();
        raw["existingAction"] = "rename-new".into();
        raw["originalAction"] = "keep".into();
        raw["protectOriginals"] = true.into();
        raw["protectedOriginalAction"] = "keep".into();
        let settings = Settings::parse(raw).unwrap();
        load_recovered_policy(&root, &catalog, &settings).unwrap();
        let key = crate::source_identity::catalog_identity_key(&alias).unwrap();
        assert!(catalog.recovered_history().unwrap().get(&key).is_none());
        assert_eq!(std::fs::read(&source).unwrap(), b"owned source");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn old_or_unverified_profiles_do_not_block_new_batch_policies() {
        use super::*;
        let parent =
            std::env::temp_dir().join(format!("jxl-admission-fresh-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&parent).unwrap();
        let fresh = parent.join("fresh");
        assert!(crate::recovered_registry::prepare_new_profile(&fresh).unwrap());
        let mut raw = serde_json::to_value(Settings::defaults("encoder", 4)).unwrap();
        raw["originalAction"] = "move".into();
        let settings = Settings::parse(raw).unwrap();
        let catalog = DropState::default();
        assert!(load_recovered_policy(&fresh, &catalog, &settings).is_ok());
        std::fs::remove_file(fresh.join("recovered-provenance-v1")).unwrap();
        assert!(load_recovered_policy(&fresh, &catalog, &settings).is_ok());
        let old = parent.join("old");
        std::fs::create_dir(&old).unwrap();
        assert!(!crate::recovered_registry::prepare_new_profile(&old).unwrap());
        assert!(load_recovered_policy(&old, &catalog, &settings).is_ok());
        std::fs::remove_dir_all(parent).unwrap();
    }
    #[cfg(all(windows, feature = "experimental-original-actions"))]
    #[test]
    fn custom_encoder_does_not_change_archive_tool_directory() {
        use super::*;
        let request = batch_coordinator::BatchRequest {
            catalog: Arc::new(DropState::default()),
            ids: vec![],
            settings: Settings::defaults("", 4),
            choices: Default::default(),
            checkpoint: PathBuf::new(),
            journal: PathBuf::new(),
            scratch_root: PathBuf::new(),
            reference_decoder: PathBuf::new(),
            encoder: PathBuf::from(r"C:\custom\cjxl.exe"),
            decoder: PathBuf::from(r"C:\app\bin\djxl.exe"),
            inspector: PathBuf::new(),
        };
        assert_eq!(
            archive_tool_path(&request).unwrap(),
            PathBuf::from(r"C:\app\bin\7za.exe")
        );
    }
    #[test]
    fn resource_errors_have_safe_actionable_messages() {
        let disk = super::safe_unsupported_message("Insufficient free disk space").unwrap();
        assert!(disk.contains("Free space"));
        assert!(disk.contains("original was kept"));
        assert!(super::safe_unsupported_message("Insufficient free disk space: secret path").is_none());
        assert!(super::safe_unsupported_message("Insufficient available memory").unwrap().contains("parallel jobs"));
    }
    #[test]
    fn gif_user_messages_are_exactly_whitelisted() {
        for message in [
            "GIF animation, transparency or metadata needs review",
            "GIF currently requires assumed sRGB, distance 0–5, effort 1–9, 8-bit or auto depth and one thread",
        ] {
            assert_eq!(super::safe_unsupported_message(message), Some(message));
            assert_eq!(super::safe_unsupported_message(&format!("{message}: secret path")), None);
        }
    }

    #[cfg(all(windows, feature = "experimental-original-actions"))]
    #[test]
    fn default_adapter_batch_runs_supported_files_and_reports_unsupported_individually() {
        use super::*;
        use std::{collections::HashMap, fs, sync::atomic::AtomicBool};
        let root =
            std::env::temp_dir().join(format!("jxl-default-adapter-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let magick = bin.join("imagemagick/magick.exe");
        let jpeg = root.join("photo.jpg");
        let png = root.join("image.png");
        let unsupported = root.join("unsupported.pfm");
        for (path, color) in [(&jpeg, "gradient:red-blue"), (&unsupported, "xc:blue")] {
            crate::process_runner::run_tool(
                &magick,
                &[
                    "-size".into(),
                    "32x20".into(),
                    color.into(),
                    path.as_os_str().into(),
                ],
                &AtomicBool::new(false),
                Duration::from_secs(30),
            )
            .unwrap();
        }
        fs::write(
            &png,
            [
                137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0,
                1, 8, 2, 0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28,
                233, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0,
                201, 254, 146, 239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
            ],
        )
        .unwrap();
        let catalog = Arc::new(DropState::default());
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&[jpeg.clone(), png.clone(), unsupported.clone()], &[]),
            &catalog,
        )
        .unwrap();
        let list = serde_json::to_value(intake).unwrap();
        let ids: Vec<String> = list["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(ids.len(), 3);
        let defaults = Settings::defaults(bin.join("cjxl.exe").to_str().unwrap(), 16);
        let request = ApiBatchRequest {
            save_successful_for_later: false,
            reviewed_source_paths: ids.iter().map(|id| (id.clone(), crate::drop_intake::display_path(&catalog.resolve_id(id).unwrap()))).collect(),
            file_ids: ids,
            settings: serde_json::to_value(defaults).unwrap(),
            color_interpretations: None,
            encoding_overrides: None,
            exr_selections: None,
            reviewed_source_identities: None,
            iff_alpha_associations: None,
        };
        let (ids, settings, entries, choices) = validate_request(request, &catalog).unwrap();
        let coordinator = Arc::new(BatchCoordinator::default());
        let (batch, receiver) = start_experimental(
            &coordinator,
            batch_coordinator::BatchRequest {
                catalog: catalog.clone(),
                ids,
                settings,
                choices,
                checkpoint: root.join("batch-queue.json"),
                journal: root.join("journal"),
                scratch_root: root.clone(),
                reference_decoder: magick,
                encoder: bin.join("cjxl.exe"),
                decoder: bin.join("djxl.exe"),
                inspector: bin.join("jxlinfo.exe"),
            },
            crate::thumbnail_commands::ThumbnailState::default(),
        )
        .unwrap();
        coordinator.drain(batch).unwrap();
        let events: Vec<_> = receiver
            .into_iter()
            .flat_map(|p| map_progress(p, &entries).unwrap())
            .collect();
        let statuses: HashMap<_, _> = events
            .iter()
            .filter_map(|e| {
                if let ConversionEvent::File { name, status, .. } = e {
                    Some((name.as_str(), *status))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(events.iter().filter(|event| matches!(event,
            ConversionEvent::File { status: "success", publication_id: Some(id), .. }
                if uuid::Uuid::parse_str(id).is_ok()
        )).count(), 2);
        assert_eq!(statuses.get("photo.jpg"), Some(&"success"));
        assert_eq!(statuses.get("image.png"), Some(&"success"));
        assert_eq!(statuses.get("unsupported.pfm"), Some(&"error"));
        assert!(events.iter().any(|e| matches!(e, ConversionEvent::File { name, message, .. } if name == "unsupported.pfm" && message == "This format is not yet supported. Original kept.")));
        assert!(matches!(
            events.last(),
            Some(ConversionEvent::Finished { .. })
        ));
        assert!(unsupported.exists());
        let mut session = RendererSession::default();
        session.begin(batch, vec![]);
        let terminal = events.last().unwrap().clone();
        for event in events.into_iter().take_while(|event| !matches!(event, ConversionEvent::Finished { .. })) {
            session.record(batch, event).unwrap();
        }
        // A renderer confirmation may never arrive. Only successful entries
        // must already be durable at the terminal event boundary.
        let session = Mutex::new(session);
        let checkpoint = root.join("batch-queue.json");
        let saved = save_at_completion(terminal.clone(), &session, &catalog, &checkpoint);
        let saved = serde_json::to_value(saved).unwrap();
        assert_eq!(saved["savedForLaterIds"].as_array().unwrap().len(), 2);
        assert!(saved.get("savedForLaterError").is_none());
        assert_eq!(crate::saved_for_later::list(&root).unwrap().len(), 2);
        fs::remove_file(&checkpoint).unwrap();
        let failed = save_at_completion(terminal, &session, &catalog, &checkpoint);
        let failed = serde_json::to_value(failed).unwrap();
        assert!(failed["savedForLaterError"].is_string());
        assert!(failed.get("savedForLaterIds").is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(all(windows, feature = "experimental-original-actions"))]
    #[test]
    fn experimental_adapter_reports_move_before_finish_and_rejects_unsupported_policy() {
        exercise_adapter_original_action(false, false);
    }
    #[cfg(all(windows, feature = "experimental-original-actions"))]
    #[test]
    fn adapter_deletes_reconstructed_jpeg_and_invalidates_catalog() {
        exercise_adapter_original_action(true, false);
    }
    #[cfg(all(windows, feature = "experimental-original-actions"))]
    #[test]
    fn adapter_moves_and_deletes_plain_verified_png() {
        exercise_adapter_original_action(false, true);
        exercise_adapter_original_action(true, true);
    }
    #[cfg(all(windows, feature = "experimental-original-actions"))]
    fn exercise_adapter_original_action(delete: bool, png_input: bool) {
        use super::*;
        use std::{fs, sync::atomic::AtomicBool};
        let root =
            std::env::temp_dir().join(format!("jxl-adapter-action-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let magick = bin.join("imagemagick/magick.exe");
        let name = if png_input { "source.png" } else { "source.jpg" };
        let source = root.join(name);
        if png_input {
            let mut encoder = png::Encoder::new(fs::File::create(&source).unwrap(), 8, 8);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_source_srgb(png::SrgbRenderingIntent::RelativeColorimetric);
            encoder.write_header().unwrap().write_image_data(&[123; 192]).unwrap();
        } else {
            crate::process_runner::run_tool(
                &magick,
                &[
                    "-size".into(),
                    "8x8".into(),
                    "xc:red".into(),
                    source.as_os_str().into(),
                ],
                &AtomicBool::new(false),
                Duration::from_secs(20),
            )
            .unwrap();
        }
        let original = fs::read(&source).unwrap();
        let catalog = Arc::new(DropState::default());
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&[source.clone()], &[]),
            &catalog,
        )
        .unwrap();
        let id = serde_json::to_value(intake).unwrap()["files"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut v = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        for (key, value) in [
            (
                "originalAction",
                serde_json::json!(if delete { "delete" } else { "move" }),
            ),
            ("protectedOriginalAction", serde_json::json!("keep")),
            ("keepOriginalIfNotSmaller", serde_json::json!(false)),
            ("outputMode", serde_json::json!("original")),
            ("existingAction", serde_json::json!("skip")),
            ("appendNames", serde_json::json!(false)),
            ("copyOutputCreationTime", serde_json::json!(false)),
            ("copyOutputModifiedTime", serde_json::json!(false)),
            ("distance", serde_json::json!(0)),
            ("effort", serde_json::json!(7)),
            ("mathMode", serde_json::json!("modular")),
            ("forceVardct", serde_json::json!(false)),
            ("encoderThreads", serde_json::json!(1)),
            ("originalSuffix", serde_json::json!("")),
        ] {
            v[key] = value;
        }
        let settings = Settings::parse(v.clone()).unwrap();
        assert!(validate_batch_settings(&settings).is_ok());
        v["originalAction"] = serde_json::json!("keep");
        v["protectedOriginalAction"] = serde_json::json!("archive");
        assert!(validate_batch_settings(&Settings::parse(v.clone()).unwrap()).is_ok());
        v["originalAction"] = serde_json::json!("recycle");
        assert!(validate_batch_settings(&Settings::parse(v.clone()).unwrap()).is_ok());
        v["protectedOriginalAction"] = serde_json::json!("move");
        assert!(validate_batch_settings(&Settings::parse(v.clone()).unwrap()).is_ok());
        v["protectOriginals"] = false.into();
        assert!(validate_batch_settings(&Settings::parse(v).unwrap()).is_err());
        let coordinator = Arc::new(BatchCoordinator::default());
        let catalog_after = catalog.clone();
        let authorized_path = catalog.resolve_id(&id).unwrap();
        let (batch, receiver) = start_experimental(
            &coordinator,
            batch_coordinator::BatchRequest {
                catalog,
                ids: vec![id.clone()],
                settings,
                choices: Default::default(),
                checkpoint: root.join("batch-queue.json"),
                journal: root.join("journal"),
                scratch_root: root.clone(),
                reference_decoder: magick,
                encoder: bin.join("cjxl.exe"),
                decoder: bin.join("djxl.exe"),
                inspector: bin.join("jxlinfo.exe"),
            },
            crate::thumbnail_commands::ThumbnailState::default(),
        )
        .unwrap();
        coordinator.drain(batch).unwrap();
        let entry = FileEntry {
            id,
            name: name.into(),
            path: source.clone(),
        };
        let events: Vec<_> = receiver
            .into_iter()
            .flat_map(|progress| map_progress(progress, std::slice::from_ref(&entry)).unwrap())
            .collect();
        assert!(matches!(
            events.last(),
            Some(ConversionEvent::Finished { .. })
        ));
        assert!(!source.exists());
        // The source no longer lives at its admitted path when Finished arrives.
        // A verified move is restorable, while a deletion remains a reference.
        let saved = crate::saved_for_later::save(
            &root, &catalog_after, vec![entry.id.clone()],
            HashMap::from([(entry.id.clone(), authorized_path)]),
        ).unwrap();
        let saved = serde_json::to_value(saved).unwrap();
        let saved_id = saved["entries"][0]["id"].as_str().unwrap().to_owned();
        let restored = crate::saved_for_later::restore(
            &root, &DropState::default(), vec![saved_id], vec![],
        ).unwrap();
        let restored = serde_json::to_value(restored).unwrap();
        assert_eq!(restored["intake"]["files"].as_array().unwrap().len(), usize::from(!delete));
        assert_eq!(restored["entries"].as_array().unwrap().len(), usize::from(delete));
        if delete {
            assert!(catalog_after.resolve_id(&entry.id).is_err());
            assert!(events.iter().any(|e| matches!(e, ConversionEvent::OriginalInvalidated { file_id } if file_id == &entry.id)));
            assert!(events.iter().any(|e| matches!(e, ConversionEvent::OriginalActionResult { status: OriginalActionStatus::Deleted, message, .. } if message.contains("permanently deleted"))));
            assert!(root.join("source.jxl").is_file());
            assert!(!root.join("_JXLBC_Originals").exists());
        } else {
            assert!(events.iter().any(|e| matches!(e, ConversionEvent::OriginalActionResult { status: OriginalActionStatus::Moved, message, .. } if message == "Original moved.")));
            assert!(events.iter().any(|e| matches!(e, ConversionEvent::OriginalMoved { old_path, new_path, .. } if old_path == &source && new_path.file_name().is_some_and(|file| file == name) && new_path.parent().and_then(|p| p.file_name()).is_some_and(|name| name == "_JXLBC_Originals"))));
            assert_eq!(
                fs::read(root.join("_JXLBC_Originals").join(name)).unwrap(),
                original
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
    use super::*;
    #[cfg(not(all(windows, feature = "experimental-original-actions")))]
    #[test]
    fn default_original_actions_are_rejected_when_action_feature_is_disabled() {
        let defaults = Settings::defaults("", 16);
        assert_eq!(
            validate_batch_settings(&defaults).unwrap_err(),
            "These batch settings are not supported yet."
        );
    }
    #[test]
    fn action_events_preserve_locations_and_fallback_messages() {
        let entry = FileEntry {
            id: "id".into(),
            name: "a.jpg".into(),
            path: PathBuf::from("C:/a.jpg"),
        };
        let action = |status, destination, can_move| batch_coordinator::Progress {
            batch_id: 1,
            sequence: 0,
            kind: ProgressKind::OriginalAction {
                index: 0,
                status,
                message: "action".into(),
                destination,
                can_move,
            },
        };
        let moved = map_progress(
            action("moved", Some(PathBuf::from("C:/archive/a.jpg")), false),
            std::slice::from_ref(&entry),
        )
        .unwrap();
        let json = serde_json::to_value(&moved[0]).unwrap();
        assert_eq!(json["type"], "original-moved");
        assert_eq!(json["oldPath"], "C:/a.jpg");
        assert_eq!(json["newPath"], "C:/archive/a.jpg");
        let outcome = serde_json::to_value(&moved[1]).unwrap();
        assert_eq!(outcome["type"], "original-action-result");
        assert_eq!(outcome["status"], "moved");
        assert_eq!(outcome["sourcePath"], "C:/a.jpg");
        assert_eq!(outcome["destinationPath"], "C:/archive/a.jpg");
        assert_eq!(outcome["canMove"], false);
        let missing = map_progress(action("moved", None, false), std::slice::from_ref(&entry)).unwrap();
        assert!(matches!(
            missing[0],
            ConversionEvent::OriginalInvalidated { .. }
        ));
        assert!(matches!(missing[1], ConversionEvent::OriginalActionResult { status: OriginalActionStatus::Blocked, .. }));
        let recycle = map_progress(
            action("recycled", Some(PathBuf::from("C:/staging/a.jpg")), false),
            std::slice::from_ref(&entry),
        ).unwrap();
        let outcome = serde_json::to_value(&recycle[0]).unwrap();
        assert_eq!(outcome["stagingPath"], "C:/staging/a.jpg");
        assert!(outcome.get("destinationPath").is_none());
        let retained = map_progress(action("kept", None, true), std::slice::from_ref(&entry)).unwrap();
        assert!(matches!(retained[0], ConversionEvent::OriginalActionResult { status: OriginalActionStatus::Kept, can_move: true, .. }));
        for (status, expected) in [(FileStatus::SucceededFallback, "Converted using lossless JPEG transcode fallback."), (FileStatus::SucceededFallbackRetained, "Converted using lossless JPEG transcode fallback; temporary retained for recovery.")] {
            let result = batch_coordinator::Progress { batch_id: 1, sequence: 0, kind: ProgressKind::FileResult { index: 0, status, error: None, output_path: None, input_bytes: None, output_bytes: None, publication_id: None, review_issue: None } };
            let events = map_progress(result, std::slice::from_ref(&entry)).unwrap();
            let json = serde_json::to_value(&events[0]).unwrap();
            assert_eq!(json["status"], "success");
            assert_eq!(json["message"], expected);
        }
    }
    #[test]
    fn sender_policy_rejects_other_windows_and_untrusted_origins() {
        let app = tauri::Url::parse("tauri://localhost/index.html").unwrap();
        let packaged = tauri::Url::parse("https://tauri.localhost/index.html").unwrap();
        let remote = tauri::Url::parse("https://evil.example/").unwrap();
        let spoof = tauri::Url::parse("https://tauri.localhost.evil.example/").unwrap();
        assert!(trusted_url("main", &app));
        assert!(trusted_url("main", &packaged));
        assert!(!trusted_url("other", &app));
        assert!(!trusted_url("main", &remote));
        assert!(!trusted_url("main", &spoof));
    }
    #[test]
    fn configured_csp_blocks_frames_and_objects_and_capability_has_no_remote_grant() {
        let config: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let csp = config["app"]["security"]["csp"].as_str().unwrap();
        let directives: std::collections::HashSet<_> = csp.split(';').map(str::trim).collect();
        assert!(directives.contains("frame-src 'none'"));
        assert!(directives.contains("object-src 'none'"));
        let capability: Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        assert_eq!(capability["windows"], serde_json::json!(["main"]));
        assert!(capability.get("remote").is_none());
    }
    #[test]
    fn app_acl_grants_only_registered_commands_to_main_window() {
        let capability: Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let manifest: Value =
            serde_json::from_str(include_str!("../gen/schemas/acl-manifests.json")).unwrap();
        let permissions = capability["permissions"].as_array().unwrap();
        let app = &manifest["__app-acl__"]["permissions"];
        for command in [
            "output_publication_blocked",
            "start_batch",
            "cancel_batch",
            "list_saved_for_later",
            "save_for_later",
            "save_queued_for_later",
            "restore_saved_for_later",
            "forget_saved_for_later",
            "cancel_background_moves",
            "preview_recovery_cleanup",
            "commit_recovery_cleanup",
            "pause_batch",
            "bootstrap",
            "file_details",
            "select_files",
            "select_output_directory",
            "authorize_output_directory",
            "authorize_selected_input_directory",
            "review_original",
        ] {
            let permission = format!("allow-{}", command.replace('_', "-"));
            assert!(permissions.iter().any(|v| v.as_str() == Some(&permission)));
            assert_eq!(
                app[&permission]["commands"]["allow"],
                serde_json::json!([command])
            );
        }
        for forbidden in [
            "delete_original",
            "move_original",
            "archive_original",
            "recycle_original",
        ] {
            let permission = format!("allow-{}", forbidden.replace('_', "-"));
            assert!(app.get(&permission).is_none());
            assert!(!permissions.iter().any(|v| v.as_str() == Some(&permission)));
        }
        assert_eq!(capability["windows"], serde_json::json!(["main"]));
        assert!(capability.get("remote").is_none());
    }
    #[test]
    fn progress_batches_are_bounded_ordered_and_terminal_is_not_lost() {
        let (send, recv) = mpsc::channel();
        for n in 0..2500 {
            send.send(batch_coordinator::Progress {
                batch_id: 7,
                sequence: n,
                kind: ProgressKind::Scheduler(BatchEvent::JobFinished {
                    index: n as usize,
                    completed: n as usize + 1,
                    total: 2500,
                }),
            })
            .unwrap();
        }
        send.send(batch_coordinator::Progress {
            batch_id: 7,
            sequence: 2500,
            kind: ProgressKind::Finished(batch_coordinator::BatchSummary::default()),
        })
        .unwrap();
        drop(send);
        let mut expected = 0;
        let mut count = 0;
        let mut terminal = false;
        while let Ok(first) = recv.try_recv() {
            let (events, done) =
                collect_progress(first, &recv, 7, &mut expected, &[], MAX_BATCH_EVENTS).unwrap();
            assert!(events.len() <= MAX_BATCH_EVENTS);
            count += events.len();
            terminal |= done;
        }
        assert_eq!(expected, 2501);
        assert_eq!(count, 2501);
        assert!(terminal);
        let (_send, recv) = mpsc::channel();
        let bad = batch_coordinator::Progress {
            batch_id: 7,
            sequence: 5,
            kind: ProgressKind::Accepted,
        };
        assert!(collect_progress(bad, &recv, 7, &mut 0, &[], MAX_BATCH_EVENTS).is_err());
    }
    #[test]
    fn file_results_use_desktop_api_shape_and_sanitize_errors() {
        let entry = FileEntry {
            id: "id".into(),
            name: "photo.png".into(),
            path: PathBuf::from("photo.png"),
        };
        let progress = batch_coordinator::Progress {
            batch_id: 1,
            sequence: 0,
            kind: ProgressKind::FileResult {
                index: 0,
                status: FileStatus::Failed,
                error: Some("sensitive internal details".into()),
                output_path: None,
                input_bytes: None,
                output_bytes: None,
                publication_id: None, review_issue: None,
            },
        };
        let events = map_progress(progress, &[entry]).unwrap();
        let json = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(json["type"], "file");
        assert_eq!(json["fileId"], "id");
        assert_eq!(json["status"], "error");
        assert!(!json.to_string().contains("sensitive"));
    }
    #[test]
    fn review_status_reason_and_issue_are_not_downgraded_to_error() {
        let entry = FileEntry {
            id: "id".into(),
            name: "source.iff".into(),
            path: PathBuf::from("source.iff"),
        };
        let progress = batch_coordinator::Progress {
            batch_id: 1,
            sequence: 0,
            kind: ProgressKind::FileResult {
                index: 0,
                status: FileStatus::NeedsReview,
                error: Some("Choose color".into()),
                output_path: None,
                input_bytes: None,
                output_bytes: None,
                publication_id: None, review_issue: Some("iff-unknown-color".into()),
            },
        };
        let event = map_progress(progress, &[entry]).unwrap();
        let json = serde_json::to_value(&event[0]).unwrap();
        assert_eq!(json["status"], "needs-review");
        assert_eq!(json["message"], "Choose color");
        assert_eq!(json["reviewIssue"], "iff-unknown-color");
    }
    #[test]
    fn unmeasured_successes_are_not_serialized_as_complete_byte_totals() {
        let progress = batch_coordinator::Progress {
            batch_id: 1,
            sequence: 0,
            kind: ProgressKind::Finished(batch_coordinator::BatchSummary {
                unmeasured_successes: 1,
                ..Default::default()
            }),
        };
        assert!(map_progress(progress, &[]).is_err());
    }
    #[test]
    fn null_per_file_placeholders_are_accepted_but_overrides_and_unknown_ids_are_not() {
        let selected = std::collections::HashSet::from(["a", "b"]);
        assert!(no_overrides(&None, &selected));
        assert!(no_overrides(
            &Some(serde_json::json!({"a": null, "b": null})),
            &selected
        ));
        assert!(!no_overrides(
            &Some(serde_json::json!({"a": "srgb"})),
            &selected
        ));
        assert!(!no_overrides(
            &Some(serde_json::json!({"other": null})),
            &selected
        ));
        assert!(!no_overrides(&Some(serde_json::json!([])), &selected));
    }
    #[test]
    fn desktop_request_accepts_mixed_identity_bound_reviews_and_maps_results() {
        let root = std::env::temp_dir().join(format!("adapter-contract-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let paths: Vec<_> = ["a.png", "b.exr", "c.iff"]
            .iter()
            .map(|n| root.join(n))
            .collect();
        for path in &paths {
            std::fs::write(path, b"fixture").unwrap();
        }
        let catalog = DropState::default();
        let intake =
            crate::drop_intake::build_result(crate::catalog::discover(&paths, &[]), &catalog)
                .unwrap();
        let files = serde_json::to_value(intake).unwrap()["files"]
            .as_array()
            .unwrap()
            .clone();
        let id_for = |extension: &str| {
            files.iter().find(|f| f["extension"] == extension).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let png = id_for(".png");
        let exr = id_for(".exr");
        let iff = id_for(".iff");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let exr_identity = crate::source_identity::SourceSnapshot::capture(&paths[1], &cancel)
            .unwrap()
            .identity;
        let iff_identity = crate::source_identity::SourceSnapshot::capture(&paths[2], &cancel)
            .unwrap()
            .identity;
        let mut settings = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        for (key, value) in [
            ("originalAction", serde_json::json!("keep")),
            ("protectedOriginalAction", serde_json::json!("keep")),
            ("keepOriginalIfNotSmaller", serde_json::json!(false)),
            ("outputMode", serde_json::json!("original")),
            ("existingAction", serde_json::json!("skip")),
            ("appendNames", serde_json::json!(false)),
            ("copyOutputCreationTime", serde_json::json!(false)),
            ("copyOutputModifiedTime", serde_json::json!(false)),
            ("distance", serde_json::json!(0)),
            ("effort", serde_json::json!(4)),
            ("mathMode", serde_json::json!("modular")),
            ("forceVardct", serde_json::json!(false)),
            ("encoderThreads", serde_json::json!(1)),
        ] {
            settings[key] = value;
        }
        let paths: HashMap<_, _> = [&png, &exr, &iff].into_iter().map(|id| (id, crate::drop_intake::display_path(&catalog.resolve_id(id).unwrap()))).collect();
        let value = serde_json::json!({"reviewedSourcePaths":paths,"fileIds":[png,exr,iff],"settings":settings,"colorInterpretations":{exr.clone():"linear-srgb",iff.clone():"srgb"},"encodingOverrides":{exr.clone():{"distance":0,"effort":4,"outputBitDepth":"auto"},iff.clone():{"effort":4}},"reviewedSourceIdentities":{exr.clone():exr_identity,iff.clone():iff_identity},"iffAlphaAssociations":{iff.clone():"straight"}});
        let request: ApiBatchRequest = serde_json::from_value(value.clone()).unwrap();
        let (ids, _, entries, choices) = validate_request(request, &catalog).unwrap();
        assert_eq!(ids.len(), 3);
        assert_eq!(choices.encoding[&exr].as_ref().unwrap().effort, Some(4));
        assert_eq!(
            choices.iff_alpha[&iff],
            Some(crate::per_file_settings::IffAlpha::Straight)
        );
        let mut moved = value.clone();
        moved["reviewedSourcePaths"][&png] = serde_json::json!("before-move.png");
        assert!(validate_request(serde_json::from_value(moved).unwrap(), &catalog)
            .unwrap_err().contains("selected original moved"));
        let mut bad = value.clone();
        bad["iffAlphaAssociations"] = serde_json::json!({exr.clone():"straight"});
        assert!(validate_request(serde_json::from_value(bad).unwrap(), &catalog).is_err());
        let mut missing_identity = value;
        missing_identity["reviewedSourceIdentities"][&iff] = serde_json::Value::Null;
        assert!(
            validate_request(serde_json::from_value(missing_identity).unwrap(), &catalog).is_err()
        );
        assert_eq!(
            choices.colors[&iff],
            Some(crate::per_file_settings::Color::Srgb)
        );
        for (index, issue) in [(1, "source-changed"), (2, "iff-unknown-color")] {
            let events = map_progress(
                batch_coordinator::Progress {
                    batch_id: 1,
                    sequence: index as u64,
                    kind: ProgressKind::FileResult {
                        index,
                        status: FileStatus::NeedsReview,
                        error: Some("Review this file".into()),
                        output_path: None,
                        input_bytes: None,
                        output_bytes: None,
                        publication_id: None, review_issue: Some(issue.into()),
                    },
                },
                &entries,
            )
            .unwrap();
            let event = serde_json::to_value(&events[0]).unwrap();
            assert_eq!(event["fileId"], ids[index]);
            assert_eq!(event["status"], "needs-review");
            assert_eq!(event["reviewIssue"], issue);
        }
        let reason = "IFF currently requires lossless modular, auto depth, effort 4 and one thread";
        let events = map_progress(
            batch_coordinator::Progress {
                batch_id: 1,
                sequence: 3,
                kind: ProgressKind::FileResult {
                    index: 2,
                    status: FileStatus::Failed,
                    error: Some(reason.into()),
                    output_path: None,
                    input_bytes: None,
                    output_bytes: None,
                    publication_id: None, review_issue: None,
                },
            },
            &entries,
        )
        .unwrap();
        assert_eq!(serde_json::to_value(&events[0]).unwrap()["message"], reason);
        let resource_events = map_progress(
            batch_coordinator::Progress {
                batch_id: 1,
                sequence: 4,
                kind: ProgressKind::FileResult {
                    index: 2,
                    status: FileStatus::Failed,
                    error: Some("Insufficient free disk space".into()),
                    output_path: None,
                    input_bytes: None,
                    output_bytes: None,
                    publication_id: None, review_issue: None,
                },
            },
            &entries,
        )
        .unwrap();
        let message = serde_json::to_value(&resource_events[0]).unwrap()["message"]
            .as_str().unwrap().to_owned();
        assert!(message.contains("Free space"));
        assert!(message.contains("original was kept"));
        let skip_reason = "Re-encoded and lossless JPEG XL outputs were both larger than the original; original kept.";
        let events = map_progress(batch_coordinator::Progress {
            batch_id: 1, sequence: 5, kind: ProgressKind::FileResult {
                index: 2, status: FileStatus::Skipped, error: Some(skip_reason.into()),
                output_path: None, input_bytes: None, output_bytes: None, publication_id: None, review_issue: None,
            },
        }, &entries).unwrap();
        assert_eq!(serde_json::to_value(&events[0]).unwrap()["message"], skip_reason);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn override_payloads_are_rejected_before_catalog_access() {
        let request = ApiBatchRequest {
            save_successful_for_later: false,
            file_ids: vec![uuid::Uuid::new_v4().to_string()],
            reviewed_source_paths: HashMap::new(),
            settings: serde_json::to_value(Settings::defaults("", 4)).unwrap(),
            color_interpretations: Some(serde_json::json!({"x":"srgb"})),
            encoding_overrides: None,
            exr_selections: None,
            reviewed_source_identities: None,
            iff_alpha_associations: None,
        };
        assert!(validate_request(request, &DropState::default())
            .unwrap_err()
            .contains("Unsupported"));
    }
}
