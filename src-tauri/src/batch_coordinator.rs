//! Private, single-batch coordinator. The separately opted-in original
//! move phase is not registered as IPC. Blocking drain and drop belong on a
//! backend worker, never the UI thread.
use crate::{
    batch_scheduler::{BatchControl, BatchEvent, JobResult},
    batch_service::PngBatchSettings,
    checkpointed_batch::{BatchError, Completed},
    drop_intake::DropState,
    jpeg_batch::JpegTools,
    mixed_batch::MixedReceipt,
    mixed_service,
    pixel_conversion::Tools,
    settings::Settings,
};
use std::{
    collections::HashSet,
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Instant,
};

#[derive(Debug)]
pub enum ProgressKind {
    Warning { name: String, message: String },
    Accepted,
    Scheduler(BatchEvent),
    FileResult {
        index: usize,
        status: FileStatus,
        error: Option<String>,
        output_path: Option<PathBuf>,
        input_bytes: Option<u64>,
        output_bytes: Option<u64>,
        review_issue: Option<String>,
        publication_id: Option<String>,
    },
    OriginalAction {
        index: usize,
        status: &'static str,
        message: String,
        destination: Option<PathBuf>,
        can_move: bool,
    },
    Finished(BatchSummary),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    Succeeded,
    SucceededPixelLossless,
    SucceededJpegComparison,
    SucceededFallback,
    SucceededFallbackRetained,
    Skipped,
    Failed,
    Cancelled,
    Panicked,
    NeedsReview,
}
#[derive(Debug)]
pub struct Progress {
    pub batch_id: u64,
    pub sequence: u64,
    pub kind: ProgressKind,
}
#[derive(Debug, Default)]
pub struct BatchSummary {
    pub succeeded: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub error: Option<String>,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub elapsed_ms: u64,
    pub unmeasured_successes: usize,
    pub needs_review: usize,
}
pub struct BatchRequest {
    pub catalog: Arc<DropState>,
    pub ids: Vec<String>,
    pub settings: Settings,
    pub choices: crate::per_file_settings::Choices,
    pub checkpoint: PathBuf,
    pub journal: PathBuf,
    pub scratch_root: PathBuf,
    pub reference_decoder: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub inspector: PathBuf,
}
#[cfg(windows)]
struct AutoContext {
    coordinator: Arc<BatchCoordinator>,
    policy: crate::original_auto_move::AutomaticMovePolicy,
    runtime: crate::original_move_coordinator::MoveRuntime,
    archive: Option<(crate::original_archive_coordinator::ArchivePolicy, PathBuf)>,
}
#[cfg(not(windows))]
struct AutoContext;
struct Active {
    id: u64,
    control: BatchControl,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    worker_id: thread::ThreadId,
    post_worker: Option<thread::ThreadId>,
}
impl Active {
    fn running(&self) -> bool {
        self.thread
            .as_ref()
            .is_none_or(|thread| !thread.is_finished())
    }
}
pub struct BatchCoordinator {
    active: Mutex<Option<Active>>,
    source_action: Mutex<()>,
    next: AtomicU64,
    #[cfg(windows)]
    receipts: crate::original_review_receipts::ReceiptRegistry,
    #[cfg(windows)]
    pub(crate) background: crate::original_auto_move::background::BackgroundMoves,
}
impl Default for BatchCoordinator {
    fn default() -> Self {
        Self {
            active: Mutex::new(None),
            source_action: Mutex::new(()),
            next: AtomicU64::new(1),
            #[cfg(windows)]
            receipts: crate::original_review_receipts::ReceiptRegistry::default(),
            #[cfg(windows)]
            background: Default::default(),
        }
    }
}
impl BatchCoordinator {
    #[cfg(test)]
    pub(crate) fn start_empty_for_test(&self) -> io::Result<u64> {
        self.start_task(|_, _, _| Ok(BatchSummary::default()))
            .map(|(id, _)| id)
    }
    #[cfg(test)]
    pub(crate) fn start_action_for_test<F>(&self, action: F) -> io::Result<u64>
    where
        F: FnOnce() -> io::Result<()> + Send + 'static,
    {
        self.start_task(move |_, _, _| {
            action()?;
            Ok(BatchSummary::default())
        })
        .map(|(id, _)| id)
    }
    #[cfg(windows)]
    pub(crate) fn review_receipts(&self) -> crate::original_review_receipts::ReceiptRegistry {
        self.receipts.clone()
    }
    /// Exclude new batches while a private original action is coordinated.
    /// All conversion entry points must use this coordinator before enabling
    /// original-file actions in the application.
    pub(crate) fn lock_for_original_action(&self) -> io::Result<std::sync::MutexGuard<'_, ()>> {
        let guard = self.source_action.try_lock().map_err(|_| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "A source action is active or its gate is unavailable",
            )
        })?;
        let active = self
            .active
            .lock()
            .map_err(|_| io::Error::other("Batch coordinator unavailable"))?;
        if active
            .as_ref()
            .is_some_and(|job| job.running() && job.post_worker != Some(thread::current().id()))
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "A batch is active",
            ));
        }
        drop(active);
        Ok(guard)
    }
    /// Permit only the existing batch worker to perform its final, exclusive
    /// source-action phase. Other threads and new batches remain excluded.
    #[cfg(windows)]
    pub(crate) fn enter_post_conversion(&self) -> io::Result<u64> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| io::Error::other("Batch coordinator unavailable"))?;
        let job = active
            .as_mut()
            .ok_or_else(|| io::Error::other("No active batch"))?;
        if job.worker_id != thread::current().id() || job.post_worker.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Only the active batch worker can enter its final phase",
            ));
        }
        job.post_worker = Some(thread::current().id());
        Ok(job.id)
    }
    /// All paths are selected by trusted backend code; IDs must already have
    /// native picker/drop authorization. Settings are validated fail-closed.
    pub fn start(&self, request: BatchRequest) -> io::Result<(u64, mpsc::Receiver<Progress>)> {
        self.start_inner(request, None)
    }
    /// Private opt-in; never registered as IPC.
    #[cfg(windows)]
    pub(crate) fn start_automatic(
        self: &Arc<Self>,
        request: BatchRequest,
        thumbnails: crate::thumbnail_commands::ThumbnailState,
    ) -> io::Result<(u64, mpsc::Receiver<Progress>)> {
        let policy =
            crate::original_auto_move::AutomaticMovePolicy::from_settings(&request.settings)?;
        let runtime = crate::original_move_coordinator::MoveRuntime::from_parts(
            self.clone(),
            request.catalog.clone(),
            thumbnails,
            request.journal.clone(),
        );
        self.start_inner(
            request,
            Some(AutoContext {
                coordinator: self.clone(),
                policy,
                runtime,
                archive: None,
            }),
        )
    }
    /// Private archive-enabled path; no IPC registration. The 7-Zip executable
    /// is selected by trusted backend code, never by a renderer argument.
    #[cfg(windows)]
    pub(crate) fn start_automatic_with_archives(
        self: &Arc<Self>,
        request: BatchRequest,
        thumbnails: crate::thumbnail_commands::ThumbnailState,
        seven_zip: PathBuf,
    ) -> io::Result<(u64, mpsc::Receiver<Progress>)> {
        if !seven_zip.is_absolute() || !seven_zip.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Trusted 7-Zip tool unavailable",
            ));
        }
        let policy = crate::original_auto_move::AutomaticMovePolicy::from_settings_allow_archive(
            &request.settings,
        )?;
        let archive =
            crate::original_archive_coordinator::ArchivePolicy::from_settings(&request.settings)?;
        let runtime = crate::original_move_coordinator::MoveRuntime::from_parts(
            self.clone(),
            request.catalog.clone(),
            thumbnails,
            request.journal.clone(),
        );
        self.start_inner(
            request,
            Some(AutoContext {
                coordinator: self.clone(),
                policy,
                runtime,
                archive: Some((archive, seven_zip)),
            }),
        )
    }
    fn start_inner(
        &self,
        request: BatchRequest,
        auto: Option<AutoContext>,
    ) -> io::Result<(u64, mpsc::Receiver<Progress>)> {
        #[cfg(windows)]
        if auto.is_some() {
            let mut v = serde_json::to_value(&request.settings).map_err(io::Error::other)?;
            v["originalAction"] = "keep".into();
            v["protectedOriginalAction"] = "keep".into();
            PngBatchSettings::from_global_mixed(&Settings::parse(v).map_err(io::Error::other)?)?;
        } else {
            PngBatchSettings::from_global_mixed(&request.settings)?;
        }
        #[cfg(not(windows))]
        {
            let _ = &auto;
            PngBatchSettings::from_global_mixed(&request.settings)?;
        }
        if request.ids.is_empty()
            || request.ids.len() > 10_000
            || [
                &request.checkpoint,
                &request.journal,
                &request.scratch_root,
                &request.reference_decoder,
                &request.encoder,
                &request.decoder,
                &request.inspector,
            ]
            .iter()
            .any(|p| !p.is_absolute())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid batch request",
            ));
        }
        let mut seen = HashSet::new();
        for id in &request.ids {
            if uuid::Uuid::parse_str(id).is_err() || !seen.insert(id) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid or duplicate file ID",
                ));
            }
            request.catalog.resolve_id(id).map_err(io::Error::other)?;
        }
        #[cfg(windows)]
        let receipts = self.receipts.clone();
        self.start_task(move |control, cancel, emit| {
            let started = Instant::now();
            let png = Tools {
                encoder: &request.encoder,
                decoder: &request.decoder,
                inspector: &request.inspector,
            };
            let jpeg = JpegTools {
                encoder: &request.encoder,
                decoder: &request.decoder,
            };
            let mut summary = BatchSummary::default();
            let mut observer = |notice: crate::checkpointed_batch::CheckpointNotice<
                '_,
                MixedReceipt,
                io::Error,
            >| match notice {
                crate::checkpointed_batch::CheckpointNotice::Progress(event) => {
                    emit(ProgressKind::Scheduler(event))
                }
                crate::checkpointed_batch::CheckpointNotice::Result { index, result } => {
                    emit(record_result(&mut summary, index, result))
                }
            };
            #[cfg(windows)]
            let report = if auto.is_some() {
                mixed_service::run_observed_auto(
                    &request.catalog,
                    &request.ids,
                    &request.settings,
                    &request.choices,
                    request.checkpoint.clone(),
                    &request.journal,
                    &request.scratch_root,
                    &request.reference_decoder,
                    &png,
                    &jpeg,
                    control,
                    cancel,
                    &mut observer,
                )?
            } else {
                mixed_service::run_observed(
                    &request.catalog,
                    &request.ids,
                    &request.settings,
                    &request.choices,
                    request.checkpoint.clone(),
                    &request.journal,
                    &request.scratch_root,
                    &request.reference_decoder,
                    &png,
                    &jpeg,
                    control,
                    cancel,
                    &mut observer,
                )?
            };
            #[cfg(not(windows))]
            let report = mixed_service::run_observed(
                &request.catalog,
                &request.ids,
                &request.settings,
                &request.choices,
                request.checkpoint.clone(),
                &request.journal,
                &request.scratch_root,
                &request.reference_decoder,
                &png,
                &jpeg,
                control,
                cancel,
                &mut observer,
            )?;
            summary.cancelled |= report.results.cancelled;
            if report.results.cancelled {
                for (index, result) in report.results.items.iter().enumerate() {
                    if result.is_none() {
                        emit(record_result(&mut summary, index, &JobResult::Cancelled));
                    }
                }
            }
            #[cfg(windows)]
            {
                let settings = serde_json::to_value(&request.settings).map_err(io::Error::other)?;
                let keep = settings["keepOriginalIfNotSmaller"] == true;
                let assume_srgb = settings["assumeUntaggedSrgb"] == true && settings["allowAssumedSrgbOriginalActions"] == true;
                let mut deferred = Vec::new();
                let mut protected_archives = Vec::new();
                let mut protected_moves = Vec::new();
                let mut recycle = Vec::new();
                let mut destinations = std::collections::HashMap::new();
                for (index, result) in report.results.items.into_iter().enumerate() {
                    if let Some(JobResult::Success(Completed::Success(receipt))) = result {
                        use crate::original_protection_evidence::AutomaticReceipt;
                        let active = auto.as_ref().filter(|_| !summary.cancelled
                            && report.resource_error.is_none() && !cancel.load(Ordering::Acquire));
                        // A comparison changes the result label only. Keep the format's original-action policy.
                        let receipt = match receipt {
                            MixedReceipt::PixelLosslessComparison(inner) => *inner,
                            other => other,
                        };
                        let receipt = match receipt {
                            // A format mismatch must follow the protected-original policy,
                            // even when the JPEG bytes can be reconstructed exactly.
                            MixedReceipt::Jpeg(value) if crate::image_signature::jpeg_name(value.commit().source_path()) =>
                                Ok(AutomaticReceipt::from(value)),
                            other @ MixedReceipt::Jpeg(_) => Err(other),
                            MixedReceipt::Png(Some(value)) | MixedReceipt::PngLosslessComparison(Some(value))
                                if active.is_some() => AutomaticReceipt::png(value, &request.decoder, &request.inspector, assume_srgb, cancel)
                                    .map_err(|value| MixedReceipt::Png(Some(value))),
                            other if active.is_some() => AutomaticReceipt::raster(
                                other, &request.decoder, &request.inspector, assume_srgb, cancel,
                            ),
                            other => Err(other),
                        };
                        let protected = receipt.is_err();
                        let can_archive = active.is_some_and(|v| v.archive.is_some());
                        let previous_archive_count = protected_archives.len();
                        let eligible = match receipt {
                            Ok(value) => {
                                if auto.as_ref().is_some_and(|context| context.policy.recycle_verified_originals)
                                    && !summary.cancelled && report.resource_error.is_none() && !cancel.load(Ordering::Acquire)
                                {
                                    recycle.push((index, value));
                                    continue;
                                }
                                if let Some(context) = auto.as_ref().filter(|_| {
                                    !summary.cancelled
                                        && report.resource_error.is_none()
                                        && !cancel.load(Ordering::Acquire)
                                }).filter(|context| context.policy.move_verified_originals || context.policy.delete_verified_originals) {
                                    match context.policy.destination(value.commit().source_path()) {
                                        Ok(destination) => {
                                            destinations.insert(
                                                request.ids[index].clone(),
                                                destination.clone(),
                                            );
                                            deferred.push(
                                                crate::original_auto_move::DeferredOriginalAction {
                                                    delete: context.policy.delete_verified_originals,
                                                    file_id: request.ids[index].clone(),
                                                    receipt: value,
                                                    destination,
                                                    enabled: true,
                                                    keep_if_not_smaller: context.policy.delete_verified_originals
                                                        && context.policy.keep_if_not_smaller,
                                                },
                                            );
                                            None
                                        }
                                        Err(error) => {
                                            emit(ProgressKind::OriginalAction {
                                                index,
                                                status: "review",
                                                message: format!(
                                                    "Original retained for review: {error}"
                                                ),
                                                destination: None,
                                                can_move: false,
                                            });
                                            Some(value.into_commit())
                                        }
                                    }
                                } else {
                                    Some(value.into_commit())
                                }
                            }
                            Err(receipt) => match receipt {
                                MixedReceipt::Jpeg(value) => Some(value.into_commit()),
                                MixedReceipt::PixelLosslessComparison(_) => unreachable!(),
                                MixedReceipt::Skipped => continue,
                                MixedReceipt::Png(value)
                                | MixedReceipt::PngLosslessComparison(value)
                                | MixedReceipt::Raster(value)
                                | MixedReceipt::Exr(value)
                                | MixedReceipt::Iff(value) => value,
                                MixedReceipt::LossyExr(Some(value)) => Some(value.into_commit()),
                                MixedReceipt::LossyJfif(Some(value)) => Some(value.into_commit()),
                                MixedReceipt::IffRgba16(Some(value)) => Some(value.into_commit()),
                                MixedReceipt::Avif(Some(value)) => Some(value.into_commit()),
                                MixedReceipt::Jxr(Some(value)) => Some(value.into_commit()),
                                MixedReceipt::JpegFallback(Some(value)) | MixedReceipt::JpegComparison(value) => value.commit,
                                MixedReceipt::JpegFallback(None) => None,
                                MixedReceipt::Webp(Some(value)) => value.pending.map(|p| p.into_commit()),
                                MixedReceipt::Webp(None) => None,
                                #[cfg(windows)]
                                MixedReceipt::Tga(Some(value)) => value.pending.map(|p| p.into_commit()),
                                #[cfg(windows)]
                                MixedReceipt::Tga(None) => None,
                                #[cfg(windows)]
                                MixedReceipt::Still(Some(value)) => Some(value.commit),
                                #[cfg(windows)]
                                MixedReceipt::Still(None) => None,
                                #[cfg(windows)]
                                MixedReceipt::BmpPixel(Some(value)) => value.pending.map(|p| p.into_commit()),
                                #[cfg(windows)]
                                MixedReceipt::BmpPixel(None) => None,
                                #[cfg(windows)]
                                MixedReceipt::Gif(Some(value)) => value.pending.map(|p| p.into_commit()),
                                #[cfg(windows)]
                                MixedReceipt::Gif(None) => None,
                                #[cfg(windows)]
                                MixedReceipt::Tiff(Some(value)) => value.pending.map(|p| p.into_commit()),
                                #[cfg(windows)]
                                MixedReceipt::Tiff(None) => None,
                                MixedReceipt::Heic(Some(value)) => Some(value.commit),
                                MixedReceipt::Heic(None) => None,
                                MixedReceipt::LossyExr(None)|MixedReceipt::LossyJfif(None)|MixedReceipt::IffRgba16(None)|MixedReceipt::Avif(None)|MixedReceipt::Jxr(None)=>None,
                            },
                        };
                        if let Some(receipt) = eligible {
                            if protected && auto.as_ref().is_some_and(|context| context.policy.moves_protected())
                                && !summary.cancelled && report.resource_error.is_none() && !cancel.load(Ordering::Acquire)
                            {
                                protected_moves.push((index, receipt));
                            } else if protected && can_archive {
                                protected_archives.push((index,receipt.archive_evidence(),Some(receipt)));
                            } else {
                                let can_move = cfg!(feature = "experimental-original-review")
                                    && (!keep || receipt.output_identity().size < receipt.source_identity().size);
                                receipts.insert(request.ids[index].clone(), receipt, keep)?;
                                if protected && auto.is_some() {
                                    emit(ProgressKind::OriginalAction {
                                        index,
                                        status: "kept",
                                        message: "Protected original retained for review.".into(),
                                        destination: None,
                                        can_move,
                                    });
                                }
                            }
                        } else if protected && auto.is_some() && protected_archives.len()==previous_archive_count {
                            emit(ProgressKind::OriginalAction {index,status:"review",message:"Original retained; this format requires review.".into(),destination:None,can_move:false});
                        }
                    }
                }
                if let Some(context) = auto {
                    let (notices, notice_receiver) = mpsc::channel();
                    let indices: std::collections::HashMap<_, _> = request
                        .ids
                        .iter()
                        .enumerate()
                        .map(|(i, id)| (id.as_str(), i))
                        .collect();
                    let mut jobs: Vec<_> = deferred.into_iter()
                        .map(crate::original_auto_move::Job::Verified).collect();
                    let mut protected_ids = std::collections::HashSet::new();
                    for (index, receipt) in protected_moves {
                        match context.policy.protected_destination(receipt.source_path()) {
                            Ok(destination) => {
                                let file_id = request.ids[index].clone();
                                destinations.insert(file_id.clone(), destination.clone());
                                protected_ids.insert(file_id.clone());
                                jobs.push(crate::original_auto_move::Job::Protected {
                                    file_id, receipt, destination,
                                });
                            }
                            Err(error) => emit(ProgressKind::OriginalAction {
                                index, status: "review", message: format!("Protected move requires review: {error}"),
                                destination: None, can_move: false,
                            }),
                        }
                    }
                    crate::original_auto_move::run_post_conversion(
                        &context.coordinator,
                        &context.runtime,
                        &request.journal,
                        jobs,
                        cancel,
                        &notices,
                        |file_id, outcome| {
                            let Some(&index) = indices.get(file_id) else {
                                return;
                            };
                            let (status, message, destination) = match outcome {
                                crate::original_auto_move::Outcome::Moved => (
                                    "moved",
                                    if protected_ids.contains(file_id) {
                                        "Protected original moved."
                                    } else {
                                        "Original moved."
                                    }.to_owned(),
                                    destinations.get(file_id).cloned(),
                                ),
                                crate::original_auto_move::Outcome::Kept => {
                                    ("kept", "Original retained by size policy.".to_owned(), None)
                                }
                                crate::original_auto_move::Outcome::Deleted => (
                                    "deleted", "Original permanently deleted after preservation verification.".to_owned(), None,
                                ),
                                crate::original_auto_move::Outcome::Review(error) => (
                                    "review",
                                    if protected_ids.contains(file_id) {
                                        format!("Protected move requires review: {error}")
                                    } else {
                                        format!("Original action requires review: {error}")
                                    },
                                    None,
                                ),
                            };
                            emit(ProgressKind::OriginalAction {
                                index,
                                status,
                                message,
                                destination,
                                can_move: false,
                            });
                        },
                    )?;
                    for (index, verified) in recycle {
                        let intent = crate::original_action_retry::RetryIntent::Recycle {
                            decoder: request.decoder.clone(),
                        };
                        let result = crate::original_retry_store::plan(
                            &request.ids[index], verified.commit(), Some(verified.verification()),
                            &intent, context.policy.keep_if_not_smaller,
                        ).and_then(|_| tauri::async_runtime::block_on(context.runtime.recycle_verified(
                            &request.ids[index], &verified, &request.decoder,
                            context.policy.keep_if_not_smaller, cancel, &notices,
                        )));
                        if result.is_ok() {
                            let _ = crate::original_retry_store::close_plan(verified.commit());
                        }
                        let (status, message, destination) = match result {
                            Ok(Some(stage)) => ("recycled", "Windows reported recycling the original. Restore returns it to the staging location.".into(), Some(stage)),
                            Ok(None) => ("kept", "Original retained by size policy.".to_owned(), None),
                            Err(error) => {
                                if !cancel.load(Ordering::Acquire) {
                                    receipts.insert_retry(request.ids[index].clone(), crate::original_action_retry::RetryReceipt::Verified(verified), intent, context.policy.keep_if_not_smaller)?;
                                }
                                ("review", format!("Recycle requires review. Check staging records and the Recycle Bin: {error}"), None)
                            },
                        };
                        emit(ProgressKind::OriginalAction { index, status, message, destination, can_move: false });
                    }
                    for notice in notice_receiver.try_iter() {
                        if let crate::original_move_coordinator::MoveNotice::Warning { name, message } = notice {
                            emit(ProgressKind::Warning { name, message });
                        } else if let crate::original_move_coordinator::MoveNotice::Invalidated { file_id } = notice {
                            if let Some(&index) = indices.get(file_id.as_str()) {
                                emit(ProgressKind::OriginalAction { index, status: "invalidated", message: "Original entry invalidated; consult the original-action result.".into(), destination: None, can_move: false });
                            }
                        }
                    }
                    if let Some((policy,tool))=&context.archive {
                        for (index,evidence,receipt) in protected_archives {
                            let timeout=serde_json::to_value(&request.settings).map_err(io::Error::other)?["encoderTimeoutMinutes"].as_u64().unwrap_or(120).saturating_mul(60).min(7200);
                            let result=crate::original_archive_coordinator::archive_protected(&context.coordinator,&request.catalog,&request.ids[index],&evidence,policy,tool,&request.scratch_root,&request.journal,Some(crate::archive_preview::Tools{magick:&request.reference_decoder,encoder:&request.encoder,decoder:&request.decoder}),cancel,std::time::Duration::from_secs(timeout));
                            let (status,message,destination)=match result {
                                Ok(crate::original_archive_coordinator::ArchiveOutcome::Created{destination,cleanup_warning,cleanup_review,..})=>{
                                    let mut message=format!("Archive verified; original retained for review. {}",cleanup_review.join(" "));
                                    if let Some(warning)=cleanup_warning {message.push(' ');message.push_str(&warning);}
                                    ("archived",message,Some(destination))
                                },
                                Ok(crate::original_archive_coordinator::ArchiveOutcome::Kept)=>("kept","Original retained by size policy.".to_owned(),None),
                                Err(error)=>("review",format!("Archive action requires review; original retained: {error}"),None),
                            };
                            emit(ProgressKind::OriginalAction{index,status,message,destination,can_move:false});
                            if let Some(receipt)=receipt {receipts.insert(request.ids[index].clone(),receipt,keep)?;}
                        }
                    }
                    summary.cancelled |= cancel.load(Ordering::Acquire);
                }
            }
            summary.error = report.resource_error.or(report.cleanup_warning);
            summary.elapsed_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
            Ok(summary)
        })
    }
    fn start_task<F>(&self, task: F) -> io::Result<(u64, mpsc::Receiver<Progress>)>
    where
        F: FnOnce(
                &BatchControl,
                &AtomicBool,
                &mut dyn FnMut(ProgressKind),
            ) -> io::Result<BatchSummary>
            + Send
            + 'static,
    {
        let _source_action = self.source_action.try_lock().map_err(|_| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "A source action is active or its gate is unavailable",
            )
        })?;
        let mut active = self
            .active
            .lock()
            .map_err(|_| io::Error::other("Batch coordinator unavailable"))?;
        if let Some(previous) = active.as_ref() {
            if previous.running() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "A batch is already active",
                ));
            }
        }
        if let Some(previous) = active.take() {
            previous
                .thread
                .expect("finished worker has a handle")
                .join()
                .map_err(|_| io::Error::other("Previous batch worker panicked"))?;
        }
        #[cfg(windows)]
        self.receipts.clear()?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let control = BatchControl::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_control = control.clone();
        let worker_cancel = cancel.clone();
        let (send, receive) = mpsc::channel();
        let (ready_send, ready_receive) = mpsc::sync_channel::<()>(0);
        let thread = thread::Builder::new()
            .name("jxl-batch-coordinator".into())
            .spawn(move || {
                if ready_receive.recv().is_err() {
                    return;
                }
                let mut sequence = 0u64;
                let mut emit = |kind| {
                    let _ = send.send(Progress {
                        batch_id: id,
                        sequence,
                        kind,
                    });
                    sequence += 1;
                };
                emit(ProgressKind::Accepted);
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    task(&worker_control, &worker_cancel, &mut emit)
                }));
                let summary = match result {
                    Ok(Ok(summary)) => summary,
                    Ok(Err(error)) => {
                        eprintln!("[JXL] Batch failed: {error}");
                        BatchSummary {
                        cancelled: worker_control.is_cancelled()
                            || worker_cancel.load(Ordering::Acquire),
                        error: Some(error.to_string()),
                        ..BatchSummary::default()
                        }
                    },
                    Err(_) => {
                        worker_control.cancel();
                        BatchSummary {
                            cancelled: true,
                            error: Some("Batch worker panicked".into()),
                            ..BatchSummary::default()
                        }
                    }
                };
                emit(ProgressKind::Finished(summary));
            })?;
        let worker_id = thread.thread().id();
        *active = Some(Active {
            id,
            control,
            cancel,
            thread: Some(thread),
            worker_id,
            post_worker: None,
        });
        // Publish the active worker before waking it, and release the startup
        // gate so an immediately finishing worker can enter its final phase.
        // A competing action still sees the active worker and is rejected.
        drop(active);
        drop(_source_action);
        ready_send
            .send(())
            .map_err(|_| io::Error::other("Batch worker failed to start"))?;
        Ok((id, receive))
    }
    pub fn set_paused(&self, id: u64, paused: bool) -> io::Result<()> {
        let active = self
            .active
            .lock()
            .map_err(|_| io::Error::other("Batch coordinator unavailable"))?;
        let job = active
            .as_ref()
            .filter(|a| a.id == id && a.running())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Batch is not active"))?;
        job.control.set_paused(paused);
        Ok(())
    }
    pub fn cancel(&self, id: u64) -> io::Result<()> {
        let active = self
            .active
            .lock()
            .map_err(|_| io::Error::other("Batch coordinator unavailable"))?;
        let job = active
            .as_ref()
            .filter(|a| a.id == id && a.running())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Batch is not active"))?;
        job.cancel.store(true, Ordering::Release);
        job.control.cancel();
        Ok(())
    }
    /// Joins all batch work; do not call on a UI or async executor thread.
    pub fn drain(&self, id: u64) -> io::Result<()> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| io::Error::other("Batch coordinator unavailable"))?;
        if active.as_ref().is_none_or(|a| a.id != id) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "Batch not found"));
        }
        let thread = active.as_mut().unwrap().thread.take().ok_or_else(|| {
            io::Error::new(io::ErrorKind::WouldBlock, "Batch is already draining")
        })?;
        drop(active);
        let result = thread
            .join()
            .map_err(|_| io::Error::other("Batch worker panicked"));
        let mut active = self
            .active
            .lock()
            .map_err(|_| io::Error::other("Batch coordinator unavailable"))?;
        if active.as_ref().is_some_and(|job| job.id == id) {
            *active = None;
        }
        result
    }
}

#[cfg(windows)]
fn record_lossy(
    summary: &mut BatchSummary,
    index: usize,
    destination: PathBuf,
    input: u64,
    output: u64,
) -> ProgressKind {
    summary.succeeded += 1;
    summary.input_bytes = summary.input_bytes.saturating_add(input);
    summary.output_bytes = summary.output_bytes.saturating_add(output);
    ProgressKind::FileResult {
        index,
        status: FileStatus::Succeeded,
        error: None,
        output_path: Some(destination),
        input_bytes: Some(input),
        output_bytes: Some(output),
        review_issue: None,
        publication_id: None,
    }
}

fn record_result(
    summary: &mut BatchSummary,
    index: usize,
    result: &JobResult<Completed<MixedReceipt>, BatchError<io::Error>>,
) -> ProgressKind {
    let mut event = summarize_result(summary, index, result);
    #[cfg(windows)]
    if let (JobResult::Success(Completed::Success(receipt)), ProgressKind::FileResult { publication_id, .. }) = (result, &mut event) {
        *publication_id = receipt.publication_id().map(str::to_owned);
    }
    event
}

fn summarize_result(
    summary: &mut BatchSummary,
    index: usize,
    result: &JobResult<Completed<MixedReceipt>, BatchError<io::Error>>,
) -> ProgressKind {
    let mut output_path = None;
    let mut input_bytes = None;
    let mut output_bytes = None;
    let mut review_issue = None;
    let mut reason = None;
    let status = match result {
        JobResult::Success(Completed::Success(receipt)) => {
            let lossless_won = matches!(receipt, MixedReceipt::PngLosslessComparison(_) | MixedReceipt::PixelLosslessComparison(_));
            let receipt = match receipt {
                MixedReceipt::PixelLosslessComparison(inner) => inner.as_ref(),
                other => other,
            };
            #[cfg(windows)]
            let record_pixels = |summary: &mut BatchSummary, index, destination, input, output| {
                let mut event = record_lossy(summary, index, destination, input, output);
                if lossless_won {
                    if let ProgressKind::FileResult { status, .. } = &mut event {
                        *status = FileStatus::SucceededPixelLossless;
                    }
                }
                event
            };
            let receipt = match receipt {
                MixedReceipt::Skipped | MixedReceipt::PixelLosslessComparison(_) => None,
                MixedReceipt::Png(value) | MixedReceipt::PngLosslessComparison(value) | MixedReceipt::Raster(value) => value.as_ref(),
                MixedReceipt::Jpeg(value) => Some(value.commit()),
                #[cfg(windows)]
                MixedReceipt::Exr(value) => value.as_ref(),
                MixedReceipt::Iff(value) => value.as_ref(),
                #[cfg(windows)]
                MixedReceipt::Jxr(Some(value)) => {
                    return record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes,
                        value.output_bytes,
                    )
                }
                #[cfg(windows)]
                MixedReceipt::Jxr(None) => None,
                #[cfg(windows)]
                MixedReceipt::Webp(Some(value)) => {
                    return record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes,
                        value.output_bytes,
                    )
                }
                #[cfg(windows)]
                MixedReceipt::Webp(None) => None,
                #[cfg(windows)]
                MixedReceipt::Tga(Some(value)) => {
                    return record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes,
                        value.output_bytes,
                    )
                }
                #[cfg(windows)]
                MixedReceipt::Tga(None) | MixedReceipt::Still(None) => None,
                #[cfg(windows)]
                MixedReceipt::Still(Some(value)) => {
                    return record_pixels(summary, index, value.destination.clone(), value.source_bytes, value.output_bytes)
                }
                #[cfg(windows)]
                MixedReceipt::BmpPixel(Some(value)) => {
                    return record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes,
                        value.output_bytes,
                    )
                }
                #[cfg(windows)]
                MixedReceipt::BmpPixel(None) => None,
                #[cfg(windows)]
                MixedReceipt::Gif(Some(value)) => {
                    return record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes,
                        value.output_bytes,
                    )
                }
                #[cfg(windows)]
                MixedReceipt::Gif(None) => None,
                #[cfg(windows)]
                MixedReceipt::Tiff(Some(value)) => {
                    return record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes,
                        value.output_bytes,
                    )
                }
                #[cfg(windows)]
                MixedReceipt::Tiff(None) => None,
                #[cfg(windows)]
                MixedReceipt::Heic(Some(value)) => {
                    return record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes,
                        value.output_bytes,
                    )
                }
                #[cfg(windows)]
                MixedReceipt::Heic(None) => None,
                #[cfg(windows)]
                MixedReceipt::LossyExr(Some(value)) => {
                    return record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes(),
                        value.output_bytes(),
                    );
                }
                #[cfg(windows)]
                MixedReceipt::LossyExr(None) => None,
                #[cfg(windows)]
                MixedReceipt::Avif(Some(value)) => {
                    return record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes(),
                        value.output_bytes(),
                    )
                }
                #[cfg(windows)]
                MixedReceipt::Avif(None) => None,
                #[cfg(windows)]
                MixedReceipt::IffRgba16(Some(value)) => {
                    return record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes,
                        value.output_bytes,
                    )
                }
                #[cfg(windows)]
                MixedReceipt::IffRgba16(None) => None,
                #[cfg(windows)]
                MixedReceipt::JpegComparison(value) => {
                    let mut event = record_pixels(summary, index, value.destination.clone(), value.source_bytes, value.output_bytes);
                    if let ProgressKind::FileResult { status, .. } = &mut event {
                        *status = FileStatus::SucceededJpegComparison;
                    }
                    return event;
                }
                #[cfg(windows)]
                MixedReceipt::JpegFallback(Some(value)) => {
                    let mut event = record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes,
                        value.output_bytes,
                    );
                    if let ProgressKind::FileResult { status, .. } = &mut event {
                        *status = if value.retained_stage.is_some() {
                            FileStatus::SucceededFallbackRetained
                        } else {
                            FileStatus::SucceededFallback
                        };
                    }
                    return event;
                }
                #[cfg(windows)]
                MixedReceipt::JpegFallback(None) => None,
                #[cfg(windows)]
                MixedReceipt::LossyJfif(Some(value)) => {
                    let mut event = record_pixels(
                        summary,
                        index,
                        value.destination.clone(),
                        value.source_bytes(),
                        value.output_bytes(),
                    );
                    if value.ancillary_metadata {
                        if let ProgressKind::FileResult { error, .. } = &mut event {
                            *error = Some("Some JPEG metadata may not be preserved; original kept.".into());
                        }
                    }
                    return event;
                }
                #[cfg(windows)]
                MixedReceipt::LossyJfif(None) => None,
            };
            if let Some(receipt) = receipt {
                summary.succeeded += 1;
                let input = receipt.source_identity().size;
                let output = receipt.output_identity().size;
                summary.input_bytes = summary.input_bytes.saturating_add(input);
                summary.output_bytes = summary.output_bytes.saturating_add(output);
                output_path = Some(receipt.destination.clone());
                input_bytes = Some(input);
                output_bytes = Some(output);
                if lossless_won { FileStatus::SucceededPixelLossless } else { FileStatus::Succeeded }
            } else {
                summary.failed += 1;
                reason = Some("Missing verified output receipt".into());
                FileStatus::Failed
            }
        }
        JobResult::Success(Completed::Skipped(value)) => {
            summary.skipped += 1;
            #[cfg(windows)]
            if matches!(value, MixedReceipt::JpegFallback(None)) {
                reason = Some("The lossless JPEG transcode was larger than the original; original kept.".into());
            }
            FileStatus::Skipped
        }
        JobResult::Failure(BatchError::Review { record, .. }) => {
            summary.needs_review += 1;
            reason = record
                .get("message")
                .and_then(|v| v.as_str())
                .map(|s| s.chars().take(512).collect());
            review_issue = record
                .get("reviewIssue")
                .and_then(|v| v.as_str())
                .filter(|s| {
                    matches!(
                        *s,
                        "exr-missing-color"
                            | "exr-channels"
                            | "iff-unknown-color"
                            | "floating-point-bit-depth"
                            | "exr-lossless-effort"
                            | "source-changed"
                            | "output-uncertain"
                    )
                })
                .map(str::to_owned);
            if review_issue.as_deref() == Some("output-uncertain") {
                output_path = record
                    .get("outputPath")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from);
            }
            FileStatus::NeedsReview
        }
        JobResult::Failure(BatchError::Work(error))
            if crate::batch_adapter::safe_unsupported_message(&error.to_string()).is_some() =>
        {
            summary.failed += 1;
            reason = Some(error.to_string());
            FileStatus::Failed
        }
        JobResult::Failure(error) | JobResult::Fatal(error) => {
            summary.failed += 1;
            reason = Some(format!("{error:?}").chars().take(512).collect());
            FileStatus::Failed
        }
        JobResult::Panicked => {
            summary.failed += 1;
            reason = Some("Worker panicked".into());
            FileStatus::Panicked
        }
        JobResult::Cancelled => {
            summary.cancelled = true;
            FileStatus::Cancelled
        }
    };
    ProgressKind::FileResult {
        index,
        status,
        error: reason,
        output_path,
        input_bytes,
        output_bytes,
        review_issue,
        publication_id: None,
    }
}
impl Drop for BatchCoordinator {
    fn drop(&mut self) {
        let active = self
            .active
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(job) = active.take() {
            job.cancel.store(true, Ordering::Release);
            job.control.cancel();
            if let Some(thread) = job.thread {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(all(test, windows))]
#[path = "dropbox_batch_tests.rs"]
mod dropbox_batch_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    #[ignore = "requires explicitly selected temporary JPEG and PNG copies"]
    fn selected_metadata_files_convert_and_move_with_comparisons() {
        use std::{fs, path::Path};
        let root = std::env::temp_dir().join(format!("jxl-metadata-batch-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        // Production keeps its checkpoint and journals in app data, not beside
        // Dropbox inputs. Let the opt-in integration test reproduce that layout.
        let state_root = std::env::var_os("JXL_TEST_STATE_ROOT").map(|base| {
            let path = std::path::PathBuf::from(base).join(format!("jxl-metadata-state-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            path
        });
        let state_dir = state_root.as_deref().unwrap_or(&root);
        let input_jpeg = std::path::PathBuf::from(std::env::var_os("JXL_TEST_JPEG").unwrap());
        let jpg = root.join(input_jpeg.file_name().unwrap());
        let png = root.join("input.png");
        fs::copy(&input_jpeg, &jpg).unwrap();
        fs::copy(std::env::var_os("JXL_TEST_PNGS").unwrap(), &png).unwrap();
        if let Some(milliseconds) = std::env::var("JXL_TEST_WAIT_MS").ok().and_then(|v| v.parse().ok()) {
            std::thread::sleep(std::time::Duration::from_millis(milliseconds));
        }
        let jpg_bytes = fs::read(&jpg).unwrap();
        let png_bytes = fs::read(&png).unwrap();
        let catalog = Arc::new(crate::drop_intake::DropState::default());
        let intake = crate::drop_intake::build_result(crate::catalog::discover(&[jpg.clone(), png.clone()], &[]), &catalog).unwrap();
        let ids: Vec<String> = serde_json::to_value(intake).unwrap()["files"].as_array().unwrap().iter()
            .map(|item| item["id"].as_str().unwrap().to_owned()).collect();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let mut settings = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        for (key, value) in [
            ("originalAction", serde_json::json!("move")),
            ("protectedOriginalAction", serde_json::json!("move")),
            ("outputMode", serde_json::json!("subfolder")),
            ("existingAction", serde_json::json!("rename-new")),
            ("assumeUntaggedSrgb", serde_json::json!(true)),
            ("compareNearLossless", serde_json::json!(true)),
            ("compareJpegTranscode", serde_json::json!(true)),
            ("jpegFallback", serde_json::json!(true)),
            ("distance", serde_json::json!(1.0)),
            ("effort", serde_json::json!(7)),
            ("forceVardct", serde_json::json!(true)),
            ("mathMode", serde_json::json!("vardct")),
            ("copyOutputCreationTime", serde_json::json!(false)),
            ("copyOutputModifiedTime", serde_json::json!(false)),
        ] { settings[key] = value; }
        let coordinator = Arc::new(BatchCoordinator::default());
        let (id, events) = coordinator.start_automatic(BatchRequest {
            catalog, ids, settings: Settings::parse(settings).unwrap(), choices: Default::default(),
            checkpoint: state_dir.join("queue.json"), journal: state_dir.join("journal"), scratch_root: root.clone(),
            reference_decoder: bin.join("imagemagick/magick.exe"), encoder: bin.join("cjxl.exe"),
            decoder: bin.join("djxl.exe"), inspector: bin.join("jxlinfo.exe"),
        }, crate::thumbnail_commands::ThumbnailState::default()).unwrap();
        coordinator.drain(id).unwrap();
        let events: Vec<_> = events.into_iter().collect();
        assert_eq!(events.iter().filter(|event| matches!(&event.kind, ProgressKind::OriginalAction { status: "moved", .. })).count(), 2, "{events:?}");
        assert_eq!(fs::read(root.join("_JXLBC_Originals").join(jpg.file_name().unwrap())).unwrap(), jpg_bytes);
        assert_eq!(fs::read(root.join("_JXLBC_Originals/input.png")).unwrap(), png_bytes);
        assert!(!jpg.exists() && !png.exists());
        assert_eq!(fs::read_dir(root.join("_JXLBC_Output")).unwrap().count(), 2);
        drop(coordinator);
        let cancel = AtomicBool::new(false);
        crate::original_move_transaction::LockWait::default()
            .retry(&cancel, || fs::remove_dir_all(&root)).unwrap();
        if let Some(path) = state_root {
            crate::original_move_transaction::LockWait::default()
                .retry(&cancel, || fs::remove_dir_all(&path)).unwrap();
        }
    }
    #[cfg(windows)]
    #[test]
    fn private_lossy_jpeg_is_archived_with_preview_and_original_retained() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("jxl-lossy-archive-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let seven = bin.join("7za.exe");
        let magick = bin.join("imagemagick/magick.exe");
        if [
            &seven,
            &magick,
            &bin.join("cjxl.exe"),
            &bin.join("djxl.exe"),
            &bin.join("jxlinfo.exe"),
        ]
        .iter()
        .any(|p| !p.is_file())
        {
            fs::remove_dir_all(root).unwrap();
            return;
        }
        let source = root.join("lossy.jpg");
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "32x20".into(),
                "gradient:red-blue".into(),
                "-interlace".into(),
                "none".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            std::time::Duration::from_secs(30),
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        let other = root.join("other.png");
        {
            let mut e = png::Encoder::new(fs::File::create(&other).unwrap(), 4, 4);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            e.write_header()
                .unwrap()
                .write_image_data(&[42u8; 48])
                .unwrap();
        }
        let other_original = fs::read(&other).unwrap();
        let catalog = Arc::new(DropState::default());
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&[source.clone(), other.clone()], &[]),
            &catalog,
        )
        .unwrap();
        let value = serde_json::to_value(intake).unwrap();
        let ids: Vec<String> = value["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].as_str().unwrap().to_owned())
            .collect();
        let mut values = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        for (k, v) in [
            ("originalAction", serde_json::json!("move")),
            ("protectedOriginalAction", serde_json::json!("archive")),
            ("archiveThumbnail", serde_json::json!(true)),
            ("archivePreset", serde_json::json!("fast")),
            ("archiveThreads", serde_json::json!(1)),
            ("keepOriginalIfNotSmaller", serde_json::json!(false)),
            ("outputMode", serde_json::json!("original")),
            ("existingAction", serde_json::json!("skip")),
            ("appendNames", serde_json::json!(false)),
            ("copyOutputCreationTime", serde_json::json!(false)),
            ("copyOutputModifiedTime", serde_json::json!(false)),
            ("distance", serde_json::json!(1.0)),
            ("effort", serde_json::json!(4)),
            ("mathMode", serde_json::json!("vardct")),
            ("forceVardct", serde_json::json!(true)),
            ("encoderThreads", serde_json::json!(1)),
            ("jpegFallback", serde_json::json!(false)),
            ("assumeUntaggedSrgb", serde_json::json!(true)),
        ] {
            values[k] = v;
        }
        let coordinator = Arc::new(BatchCoordinator::default());
        let (batch, events) = coordinator
            .start_automatic_with_archives(
                BatchRequest {
                    catalog,
                    ids,
                    settings: Settings::parse(values).unwrap(),
                    choices: Default::default(),
                    checkpoint: root.join("queue.json"),
                    journal: root.join("journal"),
                    scratch_root: root.clone(),
                    reference_decoder: magick,
                    encoder: bin.join("cjxl.exe"),
                    decoder: bin.join("djxl.exe"),
                    inspector: bin.join("jxlinfo.exe"),
                },
                crate::thumbnail_commands::ThumbnailState::default(),
                seven,
            )
            .unwrap();
        coordinator.drain(batch).unwrap();
        let events: Vec<_> = events.into_iter().collect();
        assert!(matches!(
            events.last().unwrap().kind,
            ProgressKind::Finished(_)
        ));
        assert!(
            events.iter().any(|e| matches!(
                &e.kind,
                ProgressKind::OriginalAction {
                    status: "archived",
                    ..
                }
            )),
            "{events:?}"
        );
        assert_eq!(fs::read(&source).unwrap(), original);
        // This plain sRGB PNG now qualifies for the selected normal move
        // policy when the decoded output matches its pixels exactly.
        assert!(!other.exists());
        assert_eq!(fs::read(root.join("_JXLBC_Originals/other.png")).unwrap(), other_original);
        assert!(root.join("_JXLBC_Originals/lossy.jpg.7z").exists());
        assert!(root.join("lossy.jxl").exists());
        let review =
            crate::original_archive_coordinator::review_archive_actions(&root.join("journal"))
                .unwrap();
        assert!(review.iter().any(|(_, s)| *s == "published-needs-review"));
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn private_mixed_batch_archives_protected_png_and_retains_original() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("jxl-auto-archive-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let seven = bin.join("7za.exe");
        let magick = bin.join("imagemagick/magick.exe");
        if !seven.is_file()
            || !magick.is_file()
            || !bin.join("cjxl.exe").is_file()
            || !bin.join("djxl.exe").is_file()
        {
            fs::remove_dir_all(root).unwrap();
            return;
        }
        let png = root.join("protected.png");
        let jpg = root.join("safe.jpg");
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "8x8".into(),
                "xc:red".into(),
                jpg.as_os_str().into(),
            ],
            &AtomicBool::new(false),
            std::time::Duration::from_secs(20),
        )
        .unwrap();
        let jpeg_original = fs::read(&jpg).unwrap();
        {
            let mut e = png::Encoder::new(fs::File::create(&png).unwrap(), 8, 8);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            e.add_text_chunk("Comment".into(), "Preserve this metadata".into()).unwrap();
            e.write_header()
                .unwrap()
                .write_image_data(&[33u8; 192])
                .unwrap();
        }
        let original = fs::read(&png).unwrap();
        let catalog = Arc::new(DropState::default());
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&[png.clone(), jpg.clone()], &[]),
            &catalog,
        )
        .unwrap();
        let json = serde_json::to_value(intake).unwrap();
        let ids: Vec<String> = json["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].as_str().unwrap().to_owned())
            .collect();
        let mut values = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        for (k, v) in [
            ("originalAction", serde_json::json!("move")),
            ("protectedOriginalAction", serde_json::json!("archive")),
            ("archiveThumbnail", serde_json::json!(true)),
            ("archivePreset", serde_json::json!("fast")),
            ("archiveThreads", serde_json::json!(1)),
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
        ] {
            values[k] = v;
        }
        let coordinator = Arc::new(BatchCoordinator::default());
        let (batch, events) = coordinator
            .start_automatic_with_archives(
                BatchRequest {
                    catalog,
                    ids,
                    settings: Settings::parse(values).unwrap(),
                    choices: Default::default(),
                    checkpoint: root.join("queue.json"),
                    journal: root.join("journal"),
                    scratch_root: root.clone(),
                    reference_decoder: magick,
                    encoder: bin.join("cjxl.exe"),
                    decoder: bin.join("djxl.exe"),
                    inspector: bin.join("jxlinfo.exe"),
                },
                crate::thumbnail_commands::ThumbnailState::default(),
                seven.clone(),
            )
            .unwrap();
        coordinator.drain(batch).unwrap();
        let events: Vec<_> = events.into_iter().collect();
        assert!(matches!(
            events.last().unwrap().kind,
            ProgressKind::Finished(_)
        ));
        assert!(
            events.iter().any(|e| matches!(
                &e.kind,
                ProgressKind::OriginalAction {
                    status: "archived",
                    ..
                }
            )),
            "{events:?}"
        );
        assert_eq!(fs::read(&png).unwrap(), original);
        assert!(events.iter().any(|e|matches!(&e.kind,ProgressKind::OriginalAction{status:"archived",message,..} if !message.contains("scratch retained"))),"{events:?}");
        for entry in fs::read_dir(&root)
            .unwrap()
            .map(Result::unwrap)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("jxl-archive-create-")
            })
        {
            assert!(
                fs::read_dir(entry.path()).unwrap().next().is_none(),
                "owned scratch was not cleaned"
            );
        }
        assert!(root.join("_JXLBC_Originals/protected.png.7z").exists());
        let archived = root.join("_JXLBC_Originals/protected.png.7z");
        let preview = crate::process_runner::run_tool_binary_limited(
            &seven,
            &[
                "x".into(),
                "-so".into(),
                "-bd".into(),
                "-spd".into(),
                "--".into(),
                archived.as_os_str().into(),
                "preview.jxl".into(),
            ],
            &AtomicBool::new(false),
            std::time::Duration::from_secs(30),
            16 * 1024 * 1024,
            256 * 1024 * 1024,
        )
        .unwrap()
        .0;
        assert!(!preview.is_empty());
        let preview_path = root.join("verified-preview.jxl");
        fs::write(&preview_path, &preview).unwrap();
        let decoded = crate::process_runner::run_tool_binary_limited(
            &bin.join("djxl.exe"),
            &[
                preview_path.as_os_str().into(),
                "-".into(),
                "--output_format=png".into(),
            ],
            &AtomicBool::new(false),
            std::time::Duration::from_secs(30),
            16 * 1024 * 1024,
            256 * 1024 * 1024,
        )
        .unwrap()
        .0;
        let png_reader = png::Decoder::new(std::io::Cursor::new(decoded))
            .read_info()
            .unwrap();
        assert_eq!((png_reader.info().width, png_reader.info().height), (8, 8));
        assert!(events.iter().any(|e| matches!(
            &e.kind,
            ProgressKind::OriginalAction {
                status: "moved",
                ..
            }
        )));
        assert!(!jpg.exists());
        assert_eq!(
            fs::read(root.join("_JXLBC_Originals/safe.jpg")).unwrap(),
            jpeg_original
        );
        let journal: Vec<_> = fs::read_dir(root.join("journal"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(journal
            .iter()
            .any(|s| s.starts_with("protected-archive-") && s.ends_with("-pending.json")));
        assert!(journal
            .iter()
            .any(|s| s.starts_with("protected-archive-") && s.ends_with("-published.json")));
        let saved = crate::checkpoint::QueueCheckpoint::new(root.join("queue.json"))
            .read()
            .unwrap()
            .unwrap();
        assert_eq!(saved.settings["protectedOriginalAction"], "archive");
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn private_mixed_batch_moves_only_reconstructed_jpeg_before_finished() {
        exercise_mixed_moves(false, false);
    }
    #[cfg(windows)]
    #[test]
    fn mixed_batch_moves_verified_png_when_protected_move_is_selected() {
        exercise_mixed_moves(true, false);
    }
    #[cfg(windows)]
    #[test]
    fn mixed_batch_moves_lossy_jpeg_to_protected_folder() {
        exercise_mixed_moves(true, true);
    }
    #[cfg(windows)]
    fn exercise_mixed_moves(move_protected: bool, lossy_jpeg: bool) {
        use std::fs;
        let root = std::env::temp_dir().join(format!("jxl-auto-mixed-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let magick = bin.join("imagemagick/magick.exe");
        if !magick.is_file() || !bin.join("cjxl.exe").is_file() || !bin.join("djxl.exe").is_file() {
            fs::remove_dir_all(root).unwrap();
            return;
        }
        let jpg = root.join("source.jpg");
        let png = root.join("protected.png");
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "8x8".into(),
                "xc:red".into(),
                jpg.as_os_str().into(),
            ],
            &cancel,
            std::time::Duration::from_secs(20),
        )
        .unwrap();
        let original = fs::read(&jpg).unwrap();
        {
            let mut e = png::Encoder::new(fs::File::create(&png).unwrap(), 8, 8);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            e.add_text_chunk("Comment".into(), "Preserve this metadata".into()).unwrap();
            e.write_header()
                .unwrap()
                .write_image_data(&[123u8; 192])
                .unwrap();
        }
        let misleading = root.join("jpeg-with-png-name.png");
        let mut sources = vec![jpg.clone(), png.clone()];
        if !move_protected {
            fs::write(&misleading, &original).unwrap();
            sources.push(misleading.clone());
        }
        let catalog = Arc::new(DropState::default());
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&sources, &[]),
            &catalog,
        )
        .unwrap();
        let json = serde_json::to_value(intake).unwrap();
        let ids: Vec<String> = json["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].as_str().unwrap().to_owned())
            .collect();
        let mut values = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        for (k, v) in [
            ("originalAction", serde_json::json!("move")),
            ("protectedOriginalAction", serde_json::json!(if move_protected { "move" } else { "keep" })),
            ("keepOriginalIfNotSmaller", serde_json::json!(false)),
            ("outputMode", serde_json::json!("original")),
            ("existingAction", serde_json::json!("skip")),
            ("appendNames", serde_json::json!(false)),
            ("copyOutputCreationTime", serde_json::json!(false)),
            ("copyOutputModifiedTime", serde_json::json!(false)),
            ("distance", serde_json::json!(if lossy_jpeg { 1 } else { 0 })),
            ("effort", serde_json::json!(7)),
            ("mathMode", serde_json::json!("modular")),
            ("forceVardct", serde_json::json!(false)),
            ("encoderThreads", serde_json::json!(1)),
            ("originalSuffix", serde_json::json!("")),
        ] {
            values[k] = v;
        }
        let coordinator = Arc::new(BatchCoordinator::default());
        let (batch, events) = coordinator
            .start_automatic(
                BatchRequest {
                    catalog,
                    ids,
                    settings: Settings::parse(values).unwrap(),
                    choices: Default::default(),
                    checkpoint: root.join("queue.json"),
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
        let events: Vec<_> = events.into_iter().collect();
        assert!(matches!(
            events.last().unwrap().kind,
            ProgressKind::Finished(_)
        ));
        assert!(events.iter().any(|e| matches!(
            &e.kind,
            ProgressKind::OriginalAction {
                status: "moved",
                ..
            }
        )));
        assert_eq!(events.iter().filter(|e| matches!(
            &e.kind, ProgressKind::OriginalAction { status: "moved", .. }
        )).count(), if move_protected { 2 } else { 1 }, "{events:?}");
        assert_eq!(events.iter().any(|e| matches!(
            &e.kind, ProgressKind::OriginalAction { status: "kept", message, .. }
                if message == "Protected original retained for review."
        )), !move_protected);
        assert!(!jpg.exists());
        assert_eq!(
            fs::read(root.join("_JXLBC_Originals/source.jpg")).unwrap(),
            original
        );
        if !move_protected {
            assert_eq!(fs::read(&misleading).unwrap(), original);
            assert!(misleading.with_extension("jxl").is_file());
        }
        assert_eq!(png.exists(), !move_protected);
        assert_eq!(root.join("_JXLBC_Originals/protected.png").exists(), move_protected);
        let checkpoint = crate::checkpoint::QueueCheckpoint::new(root.join("queue.json"))
            .read()
            .unwrap()
            .unwrap();
        assert_eq!(checkpoint.settings["originalAction"], "move");
        assert!(checkpoint.results.values().all(|result| {
            result["publicationId"].as_str().is_some_and(|id|
                root.join("journal").join(format!("{id}.committed.json")).is_file())
        }));
        assert!(
            crate::original_auto_move::review_deferred(&root.join("journal"))
                .unwrap()
                .iter()
                .any(|(_, s)| *s == "moved-needs-review")
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn post_conversion_phase_is_owned_only_by_batch_worker() {
        let coordinator = Arc::new(BatchCoordinator::default());
        let worker = coordinator.clone();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (id, _progress) = coordinator
            .start_task(move |_, _, _| {
                assert!(worker.lock_for_original_action().is_err());
                worker.enter_post_conversion()?;
                {
                    let _guard = worker.lock_for_original_action()?;
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                }
                Ok(BatchSummary::default())
            })
            .unwrap();
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert!(coordinator.lock_for_original_action().is_err());
        assert!(coordinator.enter_post_conversion().is_err());
        assert!(coordinator
            .start_task(|_, _, _| Ok(BatchSummary::default()))
            .is_err());
        release_tx.send(()).unwrap();
        coordinator.drain(id).unwrap();
        assert!(coordinator.lock_for_original_action().is_ok());
    }
    #[cfg(windows)]
    #[test]
    fn immediately_finishing_worker_can_enter_post_conversion() {
        for _ in 0..100 {
            let coordinator = Arc::new(BatchCoordinator::default());
            let worker = coordinator.clone();
            let (id, events) = coordinator
                .start_task(move |_, _, _| {
                    worker.enter_post_conversion()?;
                    let _guard = worker.lock_for_original_action()?;
                    Ok(BatchSummary::default())
                })
                .unwrap();
            let finished: Vec<_> = events.iter().collect();
            assert!(
                matches!(finished.last().map(|e| &e.kind), Some(ProgressKind::Finished(summary)) if summary.error.is_none())
            );
            coordinator.drain(id).unwrap();
        }
    }
    #[test]
    fn unsupported_reason_is_exposed_only_if_explicitly_safe() {
        let mut summary = BatchSummary::default();
        let reason = "IFF currently requires lossless modular, auto depth, effort 4 and one thread";
        let result = JobResult::Failure(BatchError::Work(io::Error::new(
            io::ErrorKind::Unsupported,
            reason,
        )));
        assert!(
            matches!(record_result(&mut summary, 0, &result), ProgressKind::FileResult { error: Some(message), .. } if message == reason)
        );
        let result = JobResult::Failure(BatchError::Work(io::Error::new(
            io::ErrorKind::Unsupported,
            "secret path",
        )));
        assert!(
            matches!(record_result(&mut summary, 1, &result), ProgressKind::FileResult { error: Some(message), .. } if message != "secret path")
        );
    }
    #[test]
    fn source_action_and_batch_start_exclude_each_other() {
        let coordinator = BatchCoordinator::default();
        let guard = coordinator.lock_for_original_action().unwrap();
        assert!(coordinator
            .start_task(|_, _, _| Ok(BatchSummary::default()))
            .is_err());
        drop(guard);
        let (started, release) = std::sync::mpsc::channel();
        let (proceed, wait) = std::sync::mpsc::channel();
        let (id, _) = coordinator
            .start_task(move |_, _, _| {
                started.send(()).unwrap();
                wait.recv().unwrap();
                Ok(BatchSummary::default())
            })
            .unwrap();
        release.recv().unwrap();
        assert!(coordinator.lock_for_original_action().is_err());
        proceed.send(()).unwrap();
        coordinator.drain(id).unwrap();
        assert!(coordinator.lock_for_original_action().is_ok());
    }
    use std::time::Duration;
    #[cfg(windows)]
    #[test]
    fn lossy_receipt_counts_are_propagated_to_file_and_summary() {
        let mut summary = BatchSummary::default();
        let path = std::env::temp_dir().join("output.jxl");
        let event = record_lossy(&mut summary, 3, path.clone(), 1000, 375);
        assert_eq!(
            (
                summary.succeeded,
                summary.input_bytes,
                summary.output_bytes,
                summary.unmeasured_successes
            ),
            (1, 1000, 375, 0)
        );
        assert!(
            matches!(event,ProgressKind::FileResult {index:3,status:FileStatus::Succeeded,output_path:Some(ref value),input_bytes:Some(1000),output_bytes:Some(375),..} if *value==path)
        );
    }
    #[cfg(windows)]
    #[test]
    fn jpeg_comparison_has_distinct_progress_and_verified_sizes() {
        let mut summary = BatchSummary::default();
        let receipt = MixedReceipt::JpegComparison(crate::output_commit::FallbackJpegReceipt {
            source_bytes: 1000, output_bytes: 375, destination: std::env::temp_dir().join("winner.jxl"),
            retained_stage: None, intent_path: Default::default(), completion_path: Default::default(), commit: None,
        });
        let result = JobResult::Success(Completed::Success(receipt));
        let event = record_result(&mut summary, 3, &result);
        assert!(matches!(event, ProgressKind::FileResult {
            status: FileStatus::SucceededJpegComparison, input_bytes: Some(1000), output_bytes: Some(375), ..
        }));
        assert_eq!(summary.succeeded, 1);
    }

    #[cfg(windows)]
    #[test]
    fn comparison_reports_lossless_for_restricted_pixel_receipts() {
        let mut summary = BatchSummary::default();
        let receipt = MixedReceipt::Gif(Some(crate::output_commit::GifReceipt {
            source_bytes: 1000, output_bytes: 375, destination: std::env::temp_dir().join("winner.jxl"),
            pending: None,
        }));
        let result = JobResult::Success(Completed::Success(
            MixedReceipt::PixelLosslessComparison(Box::new(receipt))
        ));
        let event = record_result(&mut summary, 3, &result);
        assert!(matches!(event, ProgressKind::FileResult {
            status: FileStatus::SucceededPixelLossless, input_bytes: Some(1000), output_bytes: Some(375), ..
        }));
        assert_eq!(summary.succeeded, 1);
    }

    #[test]
    fn review_outcomes_remain_review_with_reason_and_issue() {
        let mut summary = BatchSummary::default();
        let result: JobResult<Completed<MixedReceipt>, BatchError<io::Error>> = JobResult::Failure(
            BatchError::Review {
                error: io::Error::other("review"),
                record: serde_json::json!({"status":"needs-review","reviewIssue":"iff-unknown-color","message":"Choose color"}),
            },
        );
        let event = record_result(&mut summary, 2, &result);
        assert_eq!(summary.needs_review, 1);
        assert_eq!(summary.failed, 0);
        assert!(
            matches!(event,ProgressKind::FileResult {index:2,status:FileStatus::NeedsReview,error:Some(ref reason),review_issue:Some(ref issue),..} if reason=="Choose color" && issue=="iff-unknown-color")
        );
    }
    #[test]
    fn uncertain_output_is_reported_with_its_candidate_path() {
        let mut summary = BatchSummary::default();
        let path = std::env::temp_dir().join("candidate.jxl");
        let result: JobResult<Completed<MixedReceipt>, BatchError<io::Error>> = JobResult::Failure(
            BatchError::Review {
                error: io::Error::other("uncertain"),
                record: serde_json::json!({"status":"needs-review","reviewIssue":"output-uncertain","outputPath":path,"message":"Inspect output"}),
            },
        );
        let event = record_result(&mut summary, 0, &result);
        assert!(
            matches!(event, ProgressKind::FileResult { status: FileStatus::NeedsReview, review_issue: Some(ref issue), output_path: Some(ref output), .. } if issue == "output-uncertain" && output == &path)
        );
    }
    #[test]
    fn permits_one_batch_sequences_events_and_cancels_before_drain() {
        let coordinator = BatchCoordinator::default();
        let (ready_tx, ready_rx) = mpsc::channel();
        let (id, events) = coordinator
            .start_task(move |control, cancel, emit| {
                emit(ProgressKind::Scheduler(BatchEvent::Started { total: 1 }));
                ready_tx.send(()).unwrap();
                while !cancel.load(Ordering::Acquire) && !control.is_cancelled() {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(BatchSummary {
                    cancelled: true,
                    ..BatchSummary::default()
                })
            })
            .unwrap();
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            matches!(coordinator.start_task(|_,_,_|Ok(BatchSummary::default())),Err(ref e) if e.kind()==io::ErrorKind::AlreadyExists)
        );
        coordinator.set_paused(id, true).unwrap();
        coordinator.cancel(id).unwrap();
        coordinator.drain(id).unwrap();
        let progress: Vec<_> = events.into_iter().collect();
        assert_eq!(
            progress.iter().map(|p| p.sequence).collect::<Vec<_>>(),
            (0..progress.len() as u64).collect::<Vec<_>>()
        );
        assert!(progress.iter().all(|p| p.batch_id == id));
        assert!(matches!(
            progress.first().unwrap().kind,
            ProgressKind::Accepted
        ));
        assert!(matches!(
            progress.last().unwrap().kind,
            ProgressKind::Finished(BatchSummary {
                cancelled: true,
                ..
            })
        ));
        let (next, _) = coordinator
            .start_task(|_, _, _| Ok(BatchSummary::default()))
            .unwrap();
        assert_ne!(next, id);
        coordinator.drain(next).unwrap();
    }
    #[test]
    fn panic_emits_terminal_error_and_releases_slot() {
        let coordinator = BatchCoordinator::default();
        let (id, events) = coordinator
            .start_task(|_, _, _| -> io::Result<BatchSummary> { panic!("simulated failure") })
            .unwrap();
        coordinator.drain(id).unwrap();
        let events: Vec<_> = events.into_iter().collect();
        assert!(matches!(
            &events.last().unwrap().kind,
            ProgressKind::Finished(BatchSummary {
                cancelled: true,
                error: Some(_),
                ..
            })
        ));
    }
    #[test]
    fn cancellation_remains_available_while_another_thread_drains() {
        let coordinator = Arc::new(BatchCoordinator::default());
        let (ready_tx, ready_rx) = mpsc::channel();
        let (id, _events) = coordinator
            .start_task(move |control, _, _| {
                ready_tx.send(()).unwrap();
                while !control.is_cancelled() {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(BatchSummary {
                    cancelled: true,
                    ..BatchSummary::default()
                })
            })
            .unwrap();
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let other = coordinator.clone();
        let drain = thread::spawn(move || other.drain(id));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while coordinator
            .active
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .thread
            .is_some()
        {
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(
            matches!(coordinator.start_task(|_,_,_|Ok(BatchSummary::default())),Err(ref e) if e.kind()==io::ErrorKind::AlreadyExists)
        );
        coordinator.cancel(id).unwrap();
        drain.join().unwrap().unwrap();
    }
    #[test]
    fn unauthorized_ids_and_unsafe_settings_never_create_checkpoint() {
        let coordinator = BatchCoordinator::default();
        let path =
            std::env::temp_dir().join(format!("jxl-unaccepted-{}.json", uuid::Uuid::new_v4()));
        let mut values = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        values["originalAction"] = serde_json::json!("keep");
        values["protectedOriginalAction"] = serde_json::json!("keep");
        values["keepOriginalIfNotSmaller"] = serde_json::json!(false);
        values["outputMode"] = serde_json::json!("original");
        values["existingAction"] = serde_json::json!("skip");
        values["appendNames"] = serde_json::json!(false);
        values["copyOutputCreationTime"] = serde_json::json!(false);
        values["copyOutputModifiedTime"] = serde_json::json!(false);
        values["encoderThreads"] = serde_json::json!(1);
        let root = std::env::temp_dir();
        let request = BatchRequest {
            catalog: Arc::new(DropState::default()),
            ids: vec![uuid::Uuid::new_v4().to_string()],
            settings: Settings::parse(values).unwrap(),
            choices: Default::default(),
            checkpoint: path.clone(),
            journal: root.clone(),
            scratch_root: root.clone(),
            reference_decoder: root.join("ref.exe"),
            encoder: root.join("encoder.exe"),
            decoder: root.join("decoder.exe"),
            inspector: root.join("inspector.exe"),
        };
        assert!(coordinator.start(request).is_err());
        assert!(!path.exists());
    }
    #[cfg(windows)]
    #[test]
    fn completed_batch_retains_only_session_receipt_and_new_batch_invalidates_it() {
        let root = std::env::temp_dir().join(format!("jxl-receipt-batch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let png: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 2, 0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0,
            0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146,
            239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        std::fs::write(&source, png).unwrap();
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
        let mut values = serde_json::to_value(Settings::defaults("", 4)).unwrap();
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
            values[key] = value;
        }
        let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let coordinator = BatchCoordinator::default();
        let (batch, _) = coordinator
            .start(BatchRequest {
                catalog,
                ids: vec![id.clone()],
                settings: Settings::parse(values).unwrap(),
                choices: Default::default(),
                checkpoint: root.join("queue.json"),
                journal: root.join("journal"),
                scratch_root: root.clone(),
                reference_decoder: bin.join("imagemagick/magick.exe"),
                encoder: bin.join("cjxl.exe"),
                decoder: bin.join("djxl.exe"),
                inspector: bin.join("jxlinfo.exe"),
            })
            .unwrap();
        coordinator.drain(batch).unwrap();
        let registry = coordinator.review_receipts();
        let retained = registry.get(&id).expect("verified receipt retained");
        assert_eq!(
            retained.receipt.source_path(),
            std::fs::canonicalize(&source).unwrap()
        );
        let (new_batch, _) = coordinator
            .start_task(|_, _, _| Ok(BatchSummary::default()))
            .unwrap();
        coordinator.drain(new_batch).unwrap();
        assert!(registry.consume(&id, &retained).is_err());
        assert_eq!(std::fs::read(&source).unwrap(), png);
        std::fs::remove_dir_all(root).unwrap();
    }
}
