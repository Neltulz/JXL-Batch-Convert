//! Private mixed PNG/lossless-JPEG scheduling foundation; no IPC or original actions.
use crate::{
    batch_scheduler::{BatchControl, BatchEvent, BatchResults},
    checkpoint::{QueueCheckpoint, QueueState},
    checkpointed_batch::{self, BatchError, Completed, Outcome},
    drop_intake::DropState,
    jpeg_batch::{self, JpegJob, JpegReceipt, JpegTools},
    output_commit::CommitReceipt,
    pixel_conversion::{PngEncoding, Tools},
    png_batch::{self, PngJob},
    raster_batch::{self, RasterJob, RasterKind},
    resource_estimate::ResourceBudget,
    resource_monitor::{self, ResourceReserves},
    source_identity::SourceSnapshot,
};
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Mutex},
    time::Duration,
};

#[derive(Clone)]
pub enum MixedJob {
    Png(PngJob),
    Jpeg(JpegJob),
    Raster(RasterJob),
    #[cfg(windows)]
    LossyJfif(RasterJob),
    #[cfg(windows)]
    Exr(crate::exr_batch::ExrJob),
    #[cfg(windows)]
    Avif(crate::avif_batch::AvifJob),
    #[cfg(windows)]
    Jxr(crate::jxr_batch::JxrJob),
    #[cfg(windows)]
    Webp(crate::webp_batch::WebpJob),
    #[cfg(windows)]
    Tga(crate::tga_batch::TgaJob),
    #[cfg(windows)]
    Still(crate::still_batch::StillJob),
    #[cfg(windows)]
    BmpPixel(crate::bmp_pixel_batch::BmpPixelJob),
    #[cfg(windows)]
    Gif(crate::gif_batch::GifJob),
    #[cfg(windows)]
    Tiff(crate::tiff_batch::TiffJob),
    #[cfg(windows)]
    Heic(crate::heic_batch::HeicJob),
    IffReview(IffReviewJob),
    Unsupported(UnsupportedJob),
}
#[derive(Clone)]
pub struct UnsupportedJob {
    pub id: String,
    pub source: PathBuf,
    pub expected_identity: crate::source_identity::SourceIdentity,
    pub journal_dir: PathBuf,
}
#[derive(Clone)]
pub struct IffReviewJob {
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub expected_identity: crate::source_identity::SourceIdentity,
    pub journal_dir: PathBuf,
    pub scratch_root: PathBuf,
}
impl MixedJob {
    #[cfg(windows)]
    fn route_scratch(&mut self, staging: &crate::batch_staging::Batch) -> io::Result<()> {
        let source = self.source().to_owned();
        let scratch = match self {
            Self::Jpeg(j) => &mut j.reconstruction_root,
            Self::Raster(RasterJob { kind: RasterKind::Bmp { scratch_root }, .. }) => scratch_root,
            Self::Exr(j) => &mut j.scratch_root,
            Self::Avif(j) => &mut j.scratch_root,
            Self::Jxr(j) => &mut j.scratch_root,
            Self::Webp(j) => &mut j.scratch_root,
            Self::Tga(j) => &mut j.scratch_root,
            #[cfg(windows)]
            Self::Still(j) => &mut j.scratch_root,
            Self::BmpPixel(j) => &mut j.scratch_root,
            Self::Gif(j) => &mut j.scratch_root,
            Self::Tiff(j) => &mut j.scratch_root,
            Self::Heic(j) => &mut j.scratch_root,
            Self::IffReview(j) => &mut j.scratch_root,
            _ => return Ok(()),
        };
        *scratch = staging.scratch(&source)?;
        Ok(())
    }

    fn id(&self) -> &str {
        match self {
            Self::Png(j) => &j.id,
            Self::Jpeg(j) => &j.id,
            Self::Raster(j) => &j.id,
            #[cfg(windows)]
            Self::LossyJfif(j) => &j.id,
            #[cfg(windows)]
            Self::Exr(j) => &j.id,
            #[cfg(windows)]
            Self::Avif(j) => &j.id,
            #[cfg(windows)]
            Self::Jxr(j) => &j.id,
            #[cfg(windows)]
            Self::Webp(j) => &j.id,
            #[cfg(windows)]
            Self::Tga(j) => &j.id,
            #[cfg(windows)]
            Self::Still(j) => &j.id,
            #[cfg(windows)]
            Self::BmpPixel(j) => &j.id,
            #[cfg(windows)]
            Self::Gif(j) => &j.id,
            #[cfg(windows)]
            Self::Tiff(j) => &j.id,
            #[cfg(windows)]
            Self::Heic(j) => &j.id,
            Self::IffReview(j) => &j.id,
            Self::Unsupported(j) => &j.id,
        }
    }
    fn source(&self) -> &Path {
        match self {
            Self::Png(j) => &j.source,
            Self::Jpeg(j) => &j.source,
            Self::Raster(j) => &j.source,
            #[cfg(windows)]
            Self::LossyJfif(j) => &j.source,
            #[cfg(windows)]
            Self::Exr(j) => &j.source,
            #[cfg(windows)]
            Self::Avif(j) => &j.source,
            #[cfg(windows)]
            Self::Jxr(j) => &j.source,
            #[cfg(windows)]
            Self::Webp(j) => &j.source,
            #[cfg(windows)]
            Self::Tga(j) => &j.source,
            #[cfg(windows)]
            Self::Still(j) => &j.source,
            #[cfg(windows)]
            Self::BmpPixel(j) => &j.source,
            #[cfg(windows)]
            Self::Gif(j) => &j.source,
            #[cfg(windows)]
            Self::Tiff(j) => &j.source,
            #[cfg(windows)]
            Self::Heic(j) => &j.source,
            Self::IffReview(j) => &j.source,
            Self::Unsupported(j) => &j.source,
        }
    }
    fn destination(&self) -> &Path {
        match self {
            Self::Png(j) => &j.destination,
            Self::Jpeg(j) => &j.destination,
            Self::Raster(j) => &j.destination,
            #[cfg(windows)]
            Self::LossyJfif(j) => &j.destination,
            #[cfg(windows)]
            Self::Exr(j) => &j.destination,
            #[cfg(windows)]
            Self::Avif(j) => &j.destination,
            #[cfg(windows)]
            Self::Jxr(j) => &j.destination,
            #[cfg(windows)]
            Self::Webp(j) => &j.destination,
            #[cfg(windows)]
            Self::Tga(j) => &j.destination,
            #[cfg(windows)]
            Self::Still(j) => &j.destination,
            #[cfg(windows)]
            Self::BmpPixel(j) => &j.destination,
            #[cfg(windows)]
            Self::Gif(j) => &j.destination,
            #[cfg(windows)]
            Self::Tiff(j) => &j.destination,
            #[cfg(windows)]
            Self::Heic(j) => &j.destination,
            Self::IffReview(j) => &j.destination,
            Self::Unsupported(j) => &j.source,
        }
    }
    fn expected(&self) -> &crate::source_identity::SourceIdentity {
        match self {
            Self::Png(j) => &j.expected_identity,
            Self::Jpeg(j) => &j.expected_identity,
            Self::Raster(j) => &j.expected_identity,
            #[cfg(windows)]
            Self::LossyJfif(j) => &j.expected_identity,
            #[cfg(windows)]
            Self::Exr(j) => &j.expected_identity,
            #[cfg(windows)]
            Self::Avif(j) => &j.expected_identity,
            #[cfg(windows)]
            Self::Jxr(j) => &j.expected_identity,
            #[cfg(windows)]
            Self::Webp(j) => &j.expected_identity,
            #[cfg(windows)]
            Self::Tga(j) => &j.expected_identity,
            #[cfg(windows)]
            Self::Still(j) => &j.expected_identity,
            #[cfg(windows)]
            Self::BmpPixel(j) => &j.expected_identity,
            #[cfg(windows)]
            Self::Gif(j) => &j.expected_identity,
            #[cfg(windows)]
            Self::Tiff(j) => &j.expected_identity,
            #[cfg(windows)]
            Self::Heic(j) => &j.expected_identity,
            Self::IffReview(j) => &j.expected_identity,
            Self::Unsupported(j) => &j.expected_identity,
        }
    }
    fn paths(&self) -> Vec<PathBuf> {
        match self {
            Self::Png(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
            ],
            Self::Jpeg(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.reconstruction_root.clone(),
            ],
            Self::Raster(j) => {
                let mut paths = vec![
                    j.destination.parent().unwrap_or(&j.destination).to_owned(),
                    j.journal_dir.clone(),
                ];
                if let RasterKind::Bmp { scratch_root } = &j.kind {
                    paths.push(scratch_root.clone());
                }
                paths
            }
            #[cfg(windows)]
            Self::LossyJfif(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
            ],
            #[cfg(windows)]
            Self::Exr(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.scratch_root.clone(),
            ],
            #[cfg(windows)]
            Self::Avif(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.scratch_root.clone(),
            ],
            #[cfg(windows)]
            Self::Jxr(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.scratch_root.clone(),
            ],
            #[cfg(windows)]
            Self::Webp(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.scratch_root.clone(),
            ],
            #[cfg(windows)]
            Self::Tga(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.scratch_root.clone(),
            ],
            #[cfg(windows)]
            Self::Still(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.scratch_root.clone(),
            ],
            #[cfg(windows)]
            Self::BmpPixel(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.scratch_root.clone(),
            ],
            #[cfg(windows)]
            Self::Gif(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.scratch_root.clone(),
            ],
            #[cfg(windows)]
            Self::Tiff(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.scratch_root.clone(),
            ],
            #[cfg(windows)]
            Self::Heic(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.scratch_root.clone(),
            ],
            Self::IffReview(j) => vec![
                j.destination.parent().unwrap_or(&j.destination).to_owned(),
                j.journal_dir.clone(),
                j.scratch_root.clone(),
            ],
            Self::Unsupported(j) => vec![j.journal_dir.clone()],
        }
    }
}
pub enum MixedReceipt {
    Skipped,
    Png(Option<CommitReceipt>),
    PngLosslessComparison(Option<CommitReceipt>),
    PixelLosslessComparison(Box<MixedReceipt>),
    Jpeg(JpegReceipt),
    Raster(Option<CommitReceipt>),
    #[cfg(windows)]
    LossyJfif(Option<crate::output_commit::LossyJfifReceipt>),
    #[cfg(windows)]
    JpegFallback(Option<crate::output_commit::FallbackJpegReceipt>),
    #[cfg(windows)]
    JpegComparison(crate::output_commit::FallbackJpegReceipt),
    #[cfg(windows)]
    LossyExr(Option<crate::output_commit::LossyExrReceipt>),
    #[cfg(windows)]
    Exr(Option<CommitReceipt>),
    #[cfg(windows)]
    Avif(Option<crate::output_commit::AvifReceipt>),
    #[cfg(windows)]
    Jxr(Option<crate::output_commit::JxrSdrReceipt>),
    #[cfg(windows)]
    Webp(Option<crate::output_commit::WebpReceipt>),
    #[cfg(windows)]
    Tga(Option<crate::output_commit::TgaReceipt>),
    #[cfg(windows)]
    Still(Option<crate::still_batch::StillReceipt>),
    #[cfg(windows)]
    BmpPixel(Option<crate::output_commit::BmpPixelReceipt>),
    #[cfg(windows)]
    Gif(Option<crate::output_commit::GifReceipt>),
    #[cfg(windows)]
    Tiff(Option<crate::output_commit::TiffReceipt>),
    #[cfg(windows)]
    Heic(Option<crate::output_commit::HeicReceipt>),
    Iff(Option<CommitReceipt>),
    #[cfg(windows)]
    IffRgba16(Option<crate::output_commit::IffRgba16Receipt>),
}
impl MixedReceipt {
    /// Correlate saved results with one publication, even if another batch uses
    /// the same catalog ID and destination. This identifier grants no authority.
    #[cfg(windows)]
    pub(crate) fn publication_id(&self) -> Option<&str> {
        match self {
            Self::PixelLosslessComparison(inner) => inner.publication_id(),
            Self::Jpeg(value) => crate::original_retry_store::id(value.commit()).ok(),
            Self::Png(Some(v)) | Self::PngLosslessComparison(Some(v)) | Self::Raster(Some(v))
            | Self::Exr(Some(v)) | Self::Iff(Some(v)) => crate::original_retry_store::id(v).ok(),
            Self::Still(Some(v)) => crate::original_retry_store::id(&v.commit).ok(),
            Self::Heic(Some(v)) => crate::original_retry_store::id(&v.commit).ok(),
            Self::JpegComparison(v) | Self::JpegFallback(Some(v)) => crate::original_retry_store::publication_id(&v.intent_path).ok(),
            Self::Jxr(Some(v)) => crate::original_retry_store::publication_id(&v.intent_path).ok(),
            Self::Avif(Some(v)) => crate::original_retry_store::publication_id(&v.intent_path).ok(),
            Self::LossyJfif(Some(v)) => crate::original_retry_store::publication_id(&v.intent_path).ok(),
            Self::LossyExr(Some(v)) => crate::original_retry_store::publication_id(&v.intent_path).ok(),
            Self::IffRgba16(Some(v)) => crate::original_retry_store::publication_id(&v.intent_path).ok(),
            Self::Webp(Some(v)) => v.pending.as_ref()?.publication_id(),
            Self::Tga(Some(v)) => v.pending.as_ref()?.publication_id(),
            Self::BmpPixel(Some(v)) => v.pending.as_ref()?.publication_id(),
            Self::Gif(Some(v)) => v.pending.as_ref()?.publication_id(),
            Self::Tiff(Some(v)) => v.pending.as_ref()?.publication_id(),
            _ => None,
        }
    }

    fn verified_sizes(&self) -> Option<(u64, u64)> {
        let receipt = match self {
            Self::Skipped => None,
            Self::PixelLosslessComparison(receipt) => return receipt.verified_sizes(),
            Self::Png(value) | Self::PngLosslessComparison(value) | Self::Raster(value) | Self::Iff(value) => value.as_ref(),
            Self::Jpeg(value) => Some(value.commit()),
            #[cfg(windows)]
            Self::Exr(value) => value.as_ref(),
            #[cfg(windows)]
            Self::LossyExr(value) => {
                return value.as_ref().map(|v| (v.source_bytes(), v.output_bytes()))
            }
            #[cfg(windows)]
            Self::JpegComparison(r) => return Some((r.source_bytes, r.output_bytes)),
            #[cfg(windows)]
            Self::JpegFallback(value) => {
                return value.as_ref().map(|r| (r.source_bytes, r.output_bytes))
            }
            #[cfg(windows)]
            Self::LossyJfif(value) => {
                return value.as_ref().map(|r| (r.source_bytes(), r.output_bytes()))
            }
            #[cfg(windows)]
            Self::Avif(value) => {
                return value.as_ref().map(|r| (r.source_bytes(), r.output_bytes()))
            }
            #[cfg(windows)]
            Self::IffRgba16(value) => {
                return value.as_ref().map(|r| (r.source_bytes, r.output_bytes))
            }
            #[cfg(windows)]
            Self::Jxr(value) => return value.as_ref().map(|r| (r.source_bytes, r.output_bytes)),
            #[cfg(windows)]
            Self::Webp(value) => return value.as_ref().map(|r| (r.source_bytes, r.output_bytes)),
            #[cfg(windows)]
            Self::Tga(value) => return value.as_ref().map(|r| (r.source_bytes, r.output_bytes)),
            #[cfg(windows)]
            Self::Still(value) => return value.as_ref().map(|r| (r.source_bytes, r.output_bytes)),
            #[cfg(windows)]
            Self::BmpPixel(value) => {
                return value.as_ref().map(|r| (r.source_bytes, r.output_bytes))
            }
            #[cfg(windows)]
            Self::Gif(value) => return value.as_ref().map(|r| (r.source_bytes, r.output_bytes)),
            #[cfg(windows)]
            Self::Tiff(value) => return value.as_ref().map(|r| (r.source_bytes, r.output_bytes)),
            #[cfg(windows)]
            Self::Heic(value) => return value.as_ref().map(|r| (r.source_bytes, r.output_bytes)),
        }?;
        Some((
            receipt.source_identity().size,
            receipt.output_identity().size,
        ))
    }
}
fn record_retention(record: &mut serde_json::Value, rule_enabled: bool, sizes: Option<(u64, u64)>) {
    if let Some(object) = record.as_object_mut() {
        object.insert("originalAction".into(), serde_json::json!("kept"));
        if let Some((input, output)) = sizes {
            object.insert("inputBytes".into(), serde_json::json!(input));
            object.insert("outputBytes".into(), serde_json::json!(output));
            object.insert(
                "outputNotSmaller".into(),
                serde_json::json!(output >= input),
            );
            object.insert(
                "keepOriginalIfNotSmallerMatched".into(),
                serde_json::json!(rule_enabled && output >= input),
            );
        }
    }
}
fn record_outcome_retention(
    outcome: Outcome<MixedReceipt, io::Error>,
    enabled: bool,
    auto_move: bool,
) -> Outcome<MixedReceipt, io::Error> {
    match outcome {
        Outcome::Success { value, mut record } => {
            record_retention(&mut record, enabled, value.verified_sizes());
            #[cfg(windows)]
            if let (Some(object), Some(id)) = (record.as_object_mut(), value.publication_id()) {
                object.insert("publicationId".into(), id.into());
            }
            if auto_move && matches!(&value, MixedReceipt::Jpeg(_)
                | MixedReceipt::Png(Some(_)) | MixedReceipt::PngLosslessComparison(Some(_))) {
                if let Some(object) = record.as_object_mut() {
                    object.insert("originalAction".into(), serde_json::json!("pending-review"));
                }
            }
            Outcome::Success { value, record }
        }
        Outcome::Skipped { value, mut record } => {
            record_retention(&mut record, enabled, None);
            Outcome::Skipped { value, record }
        }
        Outcome::Failure { error, mut record } => {
            record_retention(&mut record, enabled, None);
            Outcome::Failure { error, record }
        }
        other => other,
    }
}
pub struct MixedReport {
    pub results: BatchResults<Completed<MixedReceipt>, BatchError<io::Error>>,
    pub resource_error: Option<String>,
    pub cleanup_warning: Option<String>,
}
#[cfg(all(test, windows))]
#[path = "mixed_exr_tests.rs"]
mod mixed_exr_tests;

/// Caller must provide a newly begun checkpoint and trusted tool/journal paths.
/// The catalog is authoritative for source paths; every identity is rechecked.
pub fn run<G: FnMut(BatchEvent)>(
    catalog: &DropState,
    jobs: Vec<MixedJob>,
    workers: usize,
    control: &BatchControl,
    checkpoint: &QueueCheckpoint,
    png_tools: &Tools<'_>,
    jpeg_tools: &JpegTools<'_>,
    cancel: &AtomicBool,
    timeout: Duration,
    reserves: ResourceReserves,
    encoding: &PngEncoding,
    event: G,
) -> io::Result<MixedReport> {
    run_resolved(
        |id| catalog.resolve_id(id).map_err(io::Error::other),
        jobs,
        workers,
        control,
        checkpoint,
        png_tools,
        jpeg_tools,
        cancel,
        timeout,
        reserves,
        encoding,
        event,
    )
}
pub(crate) fn run_resolved<F: Fn(&str) -> io::Result<PathBuf>, G: FnMut(BatchEvent)>(
    resolve: F,
    jobs: Vec<MixedJob>,
    workers: usize,
    control: &BatchControl,
    checkpoint: &QueueCheckpoint,
    png_tools: &Tools<'_>,
    jpeg_tools: &JpegTools<'_>,
    cancel: &AtomicBool,
    timeout: Duration,
    reserves: ResourceReserves,
    encoding: &PngEncoding,
    mut event: G,
) -> io::Result<MixedReport> {
    run_resolved_observed(
        resolve,
        None,
        jobs,
        workers,
        control,
        checkpoint,
        png_tools,
        jpeg_tools,
        cancel,
        timeout,
        reserves,
        encoding,
        false,
        Default::default(),
        |notice| {
            if let checkpointed_batch::CheckpointNotice::Progress(next) = notice {
                event(next)
            }
        },
    )
}
pub(crate) fn run_resolved_observed<
    F: Fn(&str) -> io::Result<PathBuf>,
    G: for<'a> FnMut(checkpointed_batch::CheckpointNotice<'a, MixedReceipt, io::Error>),
>(
    resolve: F,
    resolve_relative: Option<&dyn Fn(&str) -> io::Result<PathBuf>>,
    jobs: Vec<MixedJob>,
    workers: usize,
    control: &BatchControl,
    checkpoint: &QueueCheckpoint,
    png_tools: &Tools<'_>,
    jpeg_tools: &JpegTools<'_>,
    cancel: &AtomicBool,
    timeout: Duration,
    reserves: ResourceReserves,
    encoding: &PngEncoding,
    auto_move: bool,
    replacements: crate::output_collision::Plans,
    observer: G,
) -> io::Result<MixedReport> {
    if jobs.is_empty()
        || jobs.len() > 10_000
        || !(1..=32).contains(&workers)
        || timeout < Duration::from_secs(1)
        || timeout > Duration::from_secs(86400)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid mixed batch",
        ));
    }
    let saved = checkpoint
        .read()?
        .ok_or_else(|| io::Error::other("Checkpoint missing"))?;
    let saved_settings =
        crate::settings::Settings::parse(saved.settings.clone()).map_err(io::Error::other)?;
    #[cfg(windows)]
    let supported_settings = if auto_move {
        crate::original_auto_move::AutomaticMovePolicy::from_settings_allow_archive(
            &saved_settings,
        )?;
        let mut value = serde_json::to_value(&saved_settings).map_err(io::Error::other)?;
        value["originalAction"] = "keep".into();
        value["protectedOriginalAction"] = "keep".into();
        crate::batch_service::PngBatchSettings::from_global_mixed(
            &crate::settings::Settings::parse(value).map_err(io::Error::other)?,
        )?
    } else {
        crate::batch_service::PngBatchSettings::from_global_mixed(&saved_settings)?
    };
    #[cfg(not(windows))]
    let supported_settings = if auto_move {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Automatic original actions require Windows",
        ));
    } else {
        crate::batch_service::PngBatchSettings::from_global_mixed(&saved_settings)?
    };
    if !supported_settings.matches_run(workers, timeout, reserves, encoding) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Mixed batch settings differ from checkpoint",
        ));
    }
    // Build once: a linear search per item becomes quadratic for large queues.
    // Checkpoint::validate already rejects duplicate or malformed IDs.
    let checkpoint_files: std::collections::HashMap<&str, &serde_json::Value> = saved
        .files
        .iter()
        .filter_map(|file| Some((file.get("id")?.as_str()?, file)))
        .collect();
    let mut validated_bases = std::collections::HashMap::new();
    #[cfg(windows)]
    let mut validated_transcodes = std::collections::HashMap::new();
    let mut validated_lossless = std::collections::HashMap::new();
    let mut ids = HashSet::new();
    let mut sources = HashSet::new();
    let mut outputs = HashSet::new();
    for job in &jobs {
        if !job.source().is_absolute() || resolve(job.id())? != job.source() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid or unauthorized mixed job"));
        }
        let extension = crate::image_signature::extension(job.source())?;
        let supported = match job {
            MixedJob::Png(_) => matches!(extension.as_str(), "png" | "jxl"),
            MixedJob::Jpeg(_) => matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif"),
            MixedJob::Raster(job) => match &job.kind {
                RasterKind::Bmp { .. } => extension == "bmp",
                RasterKind::Jfif { reference_decoder } => {
                    reference_decoder.is_absolute()
                        && matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif")
                }
            },
            #[cfg(windows)]
            MixedJob::LossyJfif(job) => {
                matches!(&job.kind, RasterKind::Jfif { reference_decoder } if reference_decoder.is_absolute())
                    && matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif")
            }
            #[cfg(windows)]
            MixedJob::Exr(job) => {
                extension == "exr" && job.helper.is_absolute() && job.magick.is_absolute()
            }
            #[cfg(windows)]
            MixedJob::Avif(job) => extension == "avif" && job.decoder.is_absolute(),
            #[cfg(windows)]
            MixedJob::Jxr(job) => {
                matches!(extension.as_str(), "jxr" | "wdp" | "hdp") && job.helper.is_absolute()
            }
            #[cfg(windows)]
            MixedJob::Webp(job) => extension == "webp" && job.helper.is_absolute(),
            #[cfg(windows)]
            MixedJob::Tga(_) => matches!(extension.as_str(), "tga" | "icb" | "vda" | "vst"),
            #[cfg(windows)]
            MixedJob::Still(_) => crate::still_format::coder(&extension).is_some(),
            #[cfg(windows)]
            MixedJob::BmpPixel(_) => extension == "bmp",
            #[cfg(windows)]
            MixedJob::Gif(_) => extension == "gif",
            #[cfg(windows)]
            MixedJob::Tiff(job) => {
                matches!(extension.as_str(), "tif" | "tiff") && job.helper.is_absolute()
            }
            #[cfg(windows)]
            MixedJob::Heic(job) => {
                matches!(extension.as_str(), "heic" | "heif")
                    && job.helper.is_absolute()
                    && job.magick.is_absolute()
            }
            MixedJob::IffReview(_) => extension == "iff",
            MixedJob::Unsupported(job) => crate::input_validation::is_supported(&job.source),
        };
        let checkpoint_file = checkpoint_files
            .get(job.id())
            .copied()
            .ok_or_else(|| io::Error::other("Missing checkpoint file"))?;
        let checkpoint_path = checkpoint_file.get("path").and_then(|v| v.as_str());
        let saved_override = checkpoint_file
            .get("reviewedChoices")
            .map(|v| {
                let declared = job.source().extension().and_then(|v| v.to_str()).unwrap_or("");
                crate::per_file_settings::StoredChoices::parse(v, job.id(), declared)
                    .map_err(io::Error::other)
            })
            .transpose()?;
        let customized_output = saved.settings["outputMode"] != "original"
            || saved.settings["existingAction"] == "rename-new"
            || saved.settings["appendNames"] != false
            || saved.settings["outputPrefix"] != ""
            || saved.settings["outputSuffix"] != "";
        let unsupported = matches!(job, MixedJob::Unsupported(_));
        let base = if unsupported {
            job.source().to_owned()
        } else if matches!(extension.as_str(), "png" | "jxl")
            || matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif")
            || customized_output && crate::still_format::coder(&extension).is_some()
            || customized_output
                && matches!(
                    extension.as_str(),
                    "exr"
                        | "iff"
                        | "avif"
                        | "webp"
                        | "tga" | "icb" | "vda" | "vst"
                        | "bmp"
                        | "gif"
                        | "tif"
                        | "tiff"
                        | "heic"
                        | "heif"
                )
        {
            let relative = if saved.settings["outputMode"] == "specific" {
                let resolver = resolve_relative.ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "Output folder requires authorized source layout",
                    )
                })?;
                let relative = resolver(job.id())?;
                if checkpoint_file
                    .get("relativeDirectory")
                    .and_then(|v| v.as_str())
                    != relative.to_str()
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Source layout changed",
                    ));
                }
                relative
            } else {
                PathBuf::new()
            };
            #[cfg(windows)]
            let avif_depth = if let MixedJob::Avif(job) = job {
                let depth = checkpoint_file
                    .get("avifSourceDepth")
                    .and_then(|v| v.as_u64())
                    .and_then(|v| u8::try_from(v).ok());
                if depth != job.planned_source_depth
                    || depth.is_some_and(|v| ![8, 10, 12, 16].contains(&v))
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Invalid AVIF output precision plan",
                    ));
                }
                depth
            } else {
                None
            };
            #[cfg(not(windows))]
            let avif_depth = None;
            crate::mixed_output_plan::base_with_review_and_avif_depth(
                job.source(),
                &saved_settings,
                saved_override.as_ref().and_then(|s| s.encoding.as_ref()),
                saved_override.as_ref().and_then(|s| s.color.as_ref()),
                saved_override.as_ref().and_then(|s| s.iff_alpha.as_ref()),
                &relative,
                avif_depth,
            )?
        } else {
            job.source().with_extension("jxl")
        };
        let recorded_destination = checkpoint_file
            .get("plannedOutput")
            .and_then(|v| v.as_str());
        let valid_destination = if unsupported {
            recorded_destination.is_none() && job.destination() == job.source()
        } else {
            match recorded_destination {
                Some(path) => {
                    Some(path) == job.destination().to_str()
                        && crate::mixed_output_plan::valid_choice(
                            &base,
                            job.destination(),
                            saved.settings["existingAction"] == "rename-new",
                        )
                }
                None => {
                    job.destination() == job.source().with_extension("jxl")
                        && base == job.destination()
                        && saved.settings["existingAction"] == "skip"
                }
            }
        };
        if !unsupported && !matches!(job, MixedJob::Jpeg(_) | MixedJob::Raster(_))
            && crate::near_comparison::enabled(&saved.settings, saved_override.as_ref().and_then(|s| s.encoding.as_ref())) {
            let relative = if saved.settings["outputMode"] == "specific" {
                resolve_relative.ok_or_else(|| io::Error::other("Missing source layout"))?(job.id())?
            } else { PathBuf::new() };
            let alt_base = crate::mixed_output_plan::pixel_lossless_base(job.source(), &saved_settings,
                saved_override.as_ref().and_then(|s| s.encoding.as_ref()), &relative,
                saved_override.as_ref().and_then(|s| s.color.as_ref()),
                checkpoint_file.get("avifSourceDepth").and_then(|d| d.as_u64()).and_then(|d| u8::try_from(d).ok()))?;
            let target = checkpoint_file.get("losslessOutput").and_then(|v| v.as_str())
                .map(PathBuf::from).ok_or_else(|| io::Error::other("Missing lossless comparison plan"))?;
            if alt_base.parent() != job.destination().parent()
                || !(target == job.destination() && alt_base == base
                    || crate::mixed_output_plan::valid_choice(&alt_base, &target, saved.settings["existingAction"] == "rename-new")) {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid lossless comparison plan"));
            }
            if target != job.destination() && !outputs.insert(target.to_string_lossy().to_lowercase()) {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "Duplicate planned output"));
            }
            validated_lossless.insert(job.id().to_owned(), (alt_base, target));
        }
        #[cfg(windows)]
        if matches!(job, MixedJob::LossyJfif(_)) && saved.settings["compareJpegTranscode"] == true {
            let relative = if saved.settings["outputMode"] == "specific" {
                resolve_relative.ok_or_else(|| io::Error::other("Missing source layout"))?(job.id())?
            } else { PathBuf::new() };
            let alt = crate::mixed_output_plan::jpeg_transcode_base(job.source(), &saved_settings, &relative, false)?;
            let target = checkpoint_file["jpegTranscodeOutput"].as_str().map(PathBuf::from)
                .ok_or_else(|| io::Error::other("Missing JPEG comparison plan"))?;
            let shared = (base == alt && target == job.destination())
                || validated_lossless.get(job.id()).is_some_and(|(b, t)| *b == alt && *t == target);
            if alt.parent() != job.destination().parent()
                || !crate::mixed_output_plan::valid_choice(&alt, &target, saved.settings["existingAction"] == "rename-new")
                || (!shared && !outputs.insert(target.to_string_lossy().to_lowercase())) {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid JPEG comparison plan"));
            }
            validated_transcodes.insert(job.id().to_owned(), (alt, target));
        }
        validated_bases.insert(job.id().to_owned(), base);
        let identity = job.expected();
        let recorded = serde_json::to_value(identity).map_err(io::Error::other)?;
        if !supported
            || !job.source().is_absolute()
            || !job.destination().is_absolute()
            || !valid_destination
            || (!unsupported
                && !job
                    .destination()
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("jxl")))
            || checkpoint_path != job.source().to_str()
            || saved.identities.get(job.id()) != Some(&recorded)
            || job.paths().iter().any(|p| !p.is_absolute())
            || !ids.insert(job.id().to_owned())
            || !sources.insert(job.source().to_string_lossy().to_lowercase())
            || (!unsupported && !outputs.insert(job.destination().to_string_lossy().to_lowercase()))
            || saved.states.get(job.id()) != Some(&QueueState::Pending)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid or unauthorized mixed job",
            ));
        }
    }
    if ids.len() != saved.states.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Mixed batch and checkpoint disagree",
        ));
    }
    if !sources.is_disjoint(&outputs) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Output conflicts with a source",
        ));
    }
    #[cfg(windows)]
    let staging = crate::batch_staging::Batch::default();
    #[cfg(windows)]
    let jobs = {
        let mut jobs = jobs;
        for job in &mut jobs {
            job.route_scratch(&staging)?;
        }
        jobs
    };
    let paths: Vec<_> = jobs
        .iter()
        .flat_map(|job| {
            let mut paths = job.paths();
            if let Some(parent) = job.source().parent() { paths.push(parent.to_owned()); }
            paths
        })
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let mut per_file = std::collections::HashMap::new();
    for file in &saved.files {
        if let Some(value) = file.get("reviewedChoices") {
            let id = file
                .get("id")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| io::Error::other("Missing file ID"))?;
            let extension = file
                .get("extension")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| io::Error::other("Missing file extension"))?;
            let stored = crate::per_file_settings::StoredChoices::parse(value, id, extension)
                .map_err(io::Error::other)?;
            if stored.selection.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Unsupported stored per-file settings",
                ));
            }
            per_file.insert(id.to_owned(), stored);
        }
    }
    let done = AtomicBool::new(false);
    let child_cancel = AtomicBool::new(false);
    let failure = Mutex::new(None);
    let budget = ResourceBudget::default();
    let cpu = crate::near_comparison::CpuPlan::new(
        &saved.settings, workers, jobs.len(), !validated_lossless.is_empty(),
        std::thread::available_parallelism().map(usize::from).unwrap_or(1),
    );
    let results = std::thread::scope(|scope| {
        scope.spawn(|| {
            resource_monitor::monitor(&done, &child_cancel, cancel, control, &failure, || {
                resource_monitor::live_probe(&paths, reserves)
            })
        });
        let _stop = resource_monitor::StopMonitor(&done);
        let items = jobs
            .into_iter()
            .map(|job| (job.id().to_owned(), job))
            .collect();
        let execute = async |mut job: MixedJob| {
                use crate::per_file_settings::Color;
                // A source that changes or is temporarily unavailable must
                // not prevent unrelated files from entering the batch. Keep
                // the accepted identity strict and fail just this file.
                let check = crate::retry::retry_locked(&child_cancel, || {
                    SourceSnapshot::capture(job.source(), &child_cancel)
                });
                match check {
                    Ok(snapshot) if snapshot.identity == *job.expected() => {},
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => return Outcome::Cancelled,
                    #[cfg(windows)]
                    Ok(snapshot) if matches!(&job, MixedJob::LossyJfif(_))
                        && !per_file.contains_key(job.id())
                        && crate::source_identity::same_verified_output(&snapshot.identity, job.expected()) => {
                        // A sync client may alter filesystem metadata without
                        // changing the file ID, bytes, or modification time.
                        // Rebind to the current identity and still re-encode.
                        if let MixedJob::LossyJfif(jpeg) = &mut job {
                            jpeg.expected_identity = snapshot.identity;
                        }
                    },
                    Ok(_) => {
                        let reason = "Source changed since batch acceptance; original kept.";
                        let name = job.source().file_name().and_then(|s| s.to_str()).unwrap_or("source");
                        return Outcome::Failure { error: io::Error::other(reason), record: serde_json::json!({"name":name,"status":"error","message":reason}) };
                    },
                    Err(error) => {
                        let reason = "Source could not be read; original kept.";
                        let name = job.source().file_name().and_then(|s| s.to_str()).unwrap_or("source");
                        eprintln!("[JXL] Source check failed: {error}");
                        return Outcome::Failure { error, record: serde_json::json!({"name":name,"status":"error","message":reason}) };
                    },
                }
                let choice = per_file.get(job.id());
                if let Some(choice) = choice {
                    if choice.reviewed_identity.as_ref() != Some(job.expected()) {
                        let reason = "Source changed since the color preview; review it again.";
                        let name = job.source().file_name().and_then(|s| s.to_str()).unwrap_or("source");
                        return Outcome::Failure { error: io::Error::other(reason), record: serde_json::json!({"name": name,"status":"needs-review","reviewIssue":"source-changed","message":reason}) };
                    }
                    let supported = match (&job, &choice.color) {
                        (_, None) => true,
                        (MixedJob::IffReview(_), Some(Color::Srgb | Color::LinearSrgb | Color::Acescg | Color::RequireMetadata)) => true,
                        #[cfg(windows)]
                        (MixedJob::Jxr(_), Some(Color::Srgb)) => true,
                        #[cfg(windows)]
                        (MixedJob::Exr(_), Some(Color::LinearSrgb | Color::RequireMetadata)) => true,
                        _ => false,
                    };
                    if !supported {
                        let reason = "This per-file color choice is not supported by the current encoder.";
                        let name = job.source().file_name().and_then(|s| s.to_str()).unwrap_or("source");
                        return Outcome::Failure { error: io::Error::new(io::ErrorKind::Unsupported, reason), record: serde_json::json!({"name":name,"status":"error","message":reason}) };
                    }
                }
                let effective_encoding = if let Some(override_value) = choice.and_then(|c| c.encoding.as_ref()) {
                    let supported_format = match &job {
                        MixedJob::Png(_) | MixedJob::IffReview(_) | MixedJob::Jpeg(_)
                        | MixedJob::Raster(RasterJob { kind: RasterKind::Jfif { .. }, .. }) => true,
                        #[cfg(windows)]
                        MixedJob::LossyJfif(_) | MixedJob::Exr(_) | MixedJob::Avif(_) | MixedJob::Jxr(_) => true,
                        _ => false,
                    };
                    if !supported_format {
                        let reason = "Per-file encoding settings are not supported for this format.";
                        let name = job.source().file_name().and_then(|s| s.to_str()).unwrap_or("source");
                        return Outcome::Failure { error: io::Error::new(io::ErrorKind::Unsupported, reason), record: serde_json::json!({"name":name,"status":"error","message":reason}) };
                    }
                    let settings = override_value.apply_to(encoding.encoder());
                    #[cfg(windows)]
                    if matches!(job, MixedJob::LossyJfif(_)) && (!(0.1..=5.0).contains(&settings.distance) || !(1..=9).contains(&settings.effort)) {
                        let reason = "These per-file JPEG encoding settings are not supported.";
                        let name = job.source().file_name().and_then(|s| s.to_str()).unwrap_or("source");
                        return Outcome::Failure { error: io::Error::new(io::ErrorKind::Unsupported, reason), record: serde_json::json!({"name":name,"status":"error","message":reason}) };
                    }
                    match PngEncoding::new(settings, encoding.threads()) {
                        Ok(value) => Some(value.with_untagged_srgb(encoding.assumes_untagged_srgb())),
                        Err(_) => {
                            let reason = "These per-file encoding settings are not supported for PNG.";
                            let name = job.source().file_name().and_then(|s| s.to_str()).unwrap_or("source");
                            return Outcome::Failure { error: io::Error::new(io::ErrorKind::Unsupported, reason), record: serde_json::json!({"name":name,"status":"error","message":reason}) };
                        }
                    }
                } else { None };
                let selected = effective_encoding.as_ref().unwrap_or(encoding);
                let balanced = if validated_lossless.contains_key(job.id()) && matches!(job, MixedJob::Png(_)) {
                    cpu.encoder_threads.map(|threads| selected.with_threads(threads))
                } else { None };
                let selected = balanced.as_ref().unwrap_or(selected);
                // These decoders/verification pipelines intentionally use one
                // encoder thread. Automatic balancing may choose that safer
                // value per format; an explicit manual choice is not changed.
                #[cfg(windows)]
                let single_thread = if saved.settings["encoderThreads"] == "auto"
                    && matches!(&job, MixedJob::Avif(_) | MixedJob::Jxr(_) | MixedJob::Webp(_) | MixedJob::Tga(_) | MixedJob::Still(_) | MixedJob::BmpPixel(_) | MixedJob::Gif(_) | MixedJob::Tiff(_) | MixedJob::Heic(_) | MixedJob::Exr(_) | MixedJob::IffReview(_)) {
                    PngEncoding::new(selected.encoder().clone(), 1).ok().map(|v| v.with_untagged_srgb(selected.assumes_untagged_srgb()))
                } else { None };
                #[cfg(windows)]
                let actual = single_thread.as_ref().unwrap_or(selected);
                #[cfg(not(windows))]
                let actual = selected;
                let supports_advanced = match &job {
                    MixedJob::Png(_) | MixedJob::Jpeg(_) | MixedJob::Unsupported(_) => true,
                    #[cfg(windows)]
                    MixedJob::LossyJfif(_) => true,
                    #[cfg(windows)]
                    MixedJob::Tiff(_) => !actual.encoder().has_transparency_overrides(),
                    _ => false,
                };
                if actual.encoder().has_advanced_pixel_options() && !supports_advanced {
                    let reason = "This format does not support the selected progressive, decoding, transparency, or buffering settings.";
                    let name = job.source().file_name().and_then(|s| s.to_str()).unwrap_or("source");
                    return Outcome::Failure {
                        error: io::Error::new(io::ErrorKind::Unsupported, reason),
                        record: serde_json::json!({"name":name,"status":"error","message":reason}),
                    };
                }
                // Validate the effective settings after applying this file's
                // overrides, matching the settings passed to the encoder.
                #[cfg(windows)]
                let lossy_jfif_review = if saved.settings["assumeUntaggedSrgb"] != true {
                    Some("Choose an sRGB interpretation before converting JFIF")
                } else if !actual.encoder().distance.is_finite()
                    || !(0.1..=5.0).contains(&actual.encoder().distance)
                    || !(1..=9).contains(&actual.encoder().effort)
                    || (actual.threads() != 1 && saved.settings["encoderThreads"] != "auto")
                    || !actual.encoder().needs_jpeg_pixel_encoding()
                    || actual.encoder().math_mode != "vardct"
                {
                    Some("Lossy JFIF settings are not supported")
                } else {
                    None
                };
                let specialized_encoding_ok = actual.encoder().distance == 0.0 && actual.encoder().effort == 4 && actual.threads() == 1 && !actual.encoder().force_vardct && actual.encoder().math_mode == "modular" && matches!(actual.encoder().output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto);
                #[cfg(windows)]
                let jxr_encoding = crate::jxr_sdr_conversion::JxrEncoding::validate(actual).ok();
                #[cfg(windows)]
                let jxr_review = if jxr_encoding.is_none() {
                    Some("JPEG XR requires supported quality and effort settings, auto depth and one thread")
                } else { None };
                let iff_rgb_ok = if validated_lossless.contains_key(job.id()) {
                    let e = actual.encoder();
                    e.force_vardct && e.math_mode == "vardct" && (0.1..=5.0).contains(&e.distance)
                        && (1..=9).contains(&e.effort) && actual.threads() == 1
                        && matches!(e.output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto)
                } else { specialized_encoding_ok };
                let iff_settings_issue = if validated_lossless.contains_key(job.id()) {
                    "IFF comparison requires RGB8 sRGB, VarDCT, distance 0.1–5, effort 1–9, auto depth and one thread"
                } else { "IFF currently requires lossless modular, auto depth, effort 4 and one thread" };
                let current_iff_review = match choice.and_then(|c| c.color.as_ref()) {
                    Some(Color::RequireMetadata) => Some(("Choose the IFF color interpretation before conversion", Some("iff-unknown-color"))),
                    Some(Color::Srgb) => if iff_rgb_ok { None } else { Some((iff_settings_issue, None)) },
                    Some(Color::LinearSrgb | Color::Acescg) => Some(("This IFF color interpretation requires an explicit supported alpha choice", None)),
                    _ if saved.settings["iffColor"] == "unknown" => Some(("Choose the IFF color interpretation before conversion", Some("iff-unknown-color"))),
                    _ if saved.settings["iffColor"] != "srgb" => Some(("Only sRGB IFF conversion is currently supported", None)),
                    _ if !iff_rgb_ok => Some((iff_settings_issue, None)),
                    _ => None,
                };
                #[cfg(windows)]
                let lossy_exr = crate::exr_rgb_executor::LossyExrEncoding::validate(actual).ok();
                #[cfg(windows)]
                let current_exr_review = match choice.and_then(|c| c.color.as_ref()) {
                    Some(Color::RequireMetadata) => Some(("Choose the EXR color interpretation before conversion", "exr-missing-color")),
                    Some(Color::LinearSrgb) => if specialized_encoding_ok || lossy_exr.is_some() { None } else { Some(("EXR currently requires lossless modular, auto depth, effort 4 and one thread", "exr-lossless-effort")) },
                    _ if saved.settings["exrAssumeSrgb"] != true => Some(("Choose the EXR color interpretation before conversion", "exr-missing-color")),
                    _ if !specialized_encoding_ok && lossy_exr.is_none() => Some(("Unsupported EXR encoding settings", "exr-lossless-effort")),
                    _ => None,
                };
                let specialized = match &job { MixedJob::IffReview(_) => true, #[cfg(windows)] MixedJob::Exr(_) => true, _ => false };
                if saved.settings["existingAction"] == "rename-new" && specialized {
                    match job.destination().try_exists() {
                        Ok(true) => { let reason="Output became occupied; retry this file."; let name=job.source().file_name().and_then(|s|s.to_str()).unwrap_or("source"); return Outcome::Failure { error:io::Error::new(io::ErrorKind::AlreadyExists,reason),record:serde_json::json!({"name":name,"status":"error","message":reason}) }; },
                        Err(error) => return Outcome::Fatal(error),
                        Ok(false) => (),
                    }
                }
                let retry_eligible = match &job { MixedJob::Png(_) | MixedJob::Jpeg(_) => true, #[cfg(windows)] MixedJob::LossyJfif(_) | MixedJob::Raster(RasterJob { kind: RasterKind::Jfif { .. }, .. }) => true, _ => false };
                let retry_base = if saved.settings["existingAction"] == "rename-new" && retry_eligible {
                    match validated_bases.get(job.id()) { Some(path) => Some(path.clone()), None => return Outcome::Fatal(io::Error::other("Missing validated output plan")) }
                } else { None };
                #[cfg(windows)]
                let fallback_base = if !validated_transcodes.contains_key(job.id()) && !validated_lossless.contains_key(job.id()) && saved.settings["jpegFallback"] == true && (matches!(&job, MixedJob::LossyJfif(_)) || (saved.settings["preset"] == "lossless" && matches!(&job, MixedJob::Raster(RasterJob { kind: RasterKind::Jfif { .. }, .. }))))
                    && matches!(actual.encoder().output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto) {
                    let relative = if saved.settings["outputMode"] == "specific" {
                        let Some(raw)=checkpoint_files.get(job.id()).and_then(|f|f.get("relativeDirectory")).and_then(|v|v.as_str()) else {return Outcome::Fatal(io::Error::other("Missing source layout for JPEG fallback"));};
                        PathBuf::from(raw)
                    } else {PathBuf::new()};
                    match crate::mixed_output_plan::jpeg_fallback_base(job.source(), &saved_settings, &relative) {
                        Ok(base) if base.parent()==job.destination().parent() => Some(base),
                        _ => return Outcome::Fatal(io::Error::other("Invalid JPEG fallback output plan")),
                    }
                } else {None};
                let retry_id = job.id().to_owned();
                let copy_creation = saved.settings["copyOutputCreationTime"] == true;
                let copy_modified = saved.settings["copyOutputModifiedTime"] == true;
                let timestamp_helper = png_tools.decoder.parent().map(|p| p.join("remove-original.exe"));
                let timestamps = if copy_creation || copy_modified {
                    match timestamp_helper.as_deref() {
                        Some(helper) => Some(crate::output_times::TimestampPolicy { helper, creation: copy_creation, modified: copy_modified, timeout }),
                        None => return Outcome::Fatal(io::Error::other("Timestamp helper directory unavailable")),
                    }
                } else { None };
                let retry_failed = AtomicBool::new(false);
                let mut update_retry = |old:&Path,new:&Path| match checkpoint.revise_active_output(&retry_id,old,new) { Ok(()) => Ok(()), Err(error) => { retry_failed.store(true, std::sync::atomic::Ordering::Release); Err(error) } };
                let retry = retry_base.as_deref().map(|base| crate::output_commit::RenameRetry {base, checkpoint_update:&mut update_retry as &mut (dyn FnMut(&Path,&Path)->io::Result<()> + Send)});
                let skip_jpeg = if matches!(&job, MixedJob::Jpeg(_)) && saved.settings["existingAction"] == "skip" {
                    match job.destination().try_exists() {
                        Ok(exists) => exists,
                        Err(error) => {
                            let name = job.source().file_name().and_then(|s| s.to_str()).unwrap_or("source");
                            return Outcome::Failure { record: serde_json::json!({"name":name,"status":"error","message":error.to_string()}), error };
                        }
                    }
                } else { false };
                let mut comparison = validated_lossless.get(&retry_id).map(|(base, target)| crate::near_comparison::Comparison {
                    plan: png_batch::ComparisonPlan { base, target, checkpoint, id: &retry_id, rename_new: saved.settings["existingAction"] == "rename-new" },
                    threshold_percent: saved.settings["compareLosslessThresholdPercent"].as_u64().unwrap_or(1) as u8,
                    parallel: cpu.parallel,
                    sizes: None, occupied: false,
                });
                #[cfg(windows)]
                let mut transcode = validated_transcodes.get(&retry_id).map(|(base, target)| crate::near_comparison::Comparison {
                    plan: png_batch::ComparisonPlan { base, target, checkpoint, id: &retry_id, rename_new: saved.settings["existingAction"] == "rename-new" },
                    threshold_percent: saved.settings["compareLosslessThresholdPercent"].as_u64().unwrap_or(1) as u8,
                    parallel: false, sizes: None, occupied: false,
                });
                let fixed_lossless_effort = matches!(job.source().extension().and_then(|v| v.to_str()).unwrap_or("").to_ascii_lowercase().as_str(), "avif" | "exr");
                let outcome = match job {
                MixedJob::Unsupported(job) => {
                    let name=job.source.file_name().and_then(|v|v.to_str()).unwrap_or("source");
                    let extension=job.source.extension().and_then(|v|v.to_str()).unwrap_or("unknown");
                    let reason=if extension.eq_ignore_ascii_case("bmp") {
                        "BMP conversion does not yet support these output settings. Original kept.".to_owned()
                    } else { format!("The .{extension} format is not yet supported for conversion. Original kept.") };
                    Outcome::Failure { error: io::Error::new(io::ErrorKind::Unsupported,reason.clone()), record: serde_json::json!({"name":name,"status":"error","message":reason}) }
                },
                MixedJob::Png(job) => match png_batch::execute_job(
                    job,
                    control,
                    &child_cancel,
                    png_tools,
                    timeout,
                    effective_encoding.as_ref().unwrap_or(encoding),
                    &budget,
                    reserves,
                    &failure,
                    retry,
                    timestamps,
                    comparison.as_mut(),
                ).await {
                    Outcome::Success { value, mut record } => {
                        let actual = effective_encoding.as_ref().unwrap_or(encoding).encoder();
                        record["distance"] = if record["comparisonWon"] == true { serde_json::json!(0.0) } else { serde_json::json!(actual.distance) };
                        record["effort"] = serde_json::json!(actual.effort);
                        record["outputBitDepth"] = match (&actual.output_bit_depth, record["comparisonWon"] == true) {
                            (crate::encoder_arguments::OutputBitDepth::Bits(bits), false) => serde_json::json!(bits),
                            _ => serde_json::json!("auto"),
                        };
                        let value = if record["comparisonWon"] == true { MixedReceipt::PngLosslessComparison(value) } else { MixedReceipt::Png(value) };
                        Outcome::Success { value, record }
                    },
                    Outcome::Skipped { value, record } => Outcome::Skipped {
                        value: MixedReceipt::Png(value),
                        record,
                    },
                    Outcome::Failure { error, record } => Outcome::Failure { error, record },
                    Outcome::Fatal(error) => Outcome::Fatal(error),
                    Outcome::Cancelled => Outcome::Cancelled,
                },
                MixedJob::Jpeg(job) if skip_jpeg => {
                    let name = job.source.file_name().and_then(|s| s.to_str()).unwrap_or("source");
                    Outcome::Skipped { value: MixedReceipt::Skipped, record: serde_json::json!({"name":name,"status":"skipped","outputPath":job.destination,"message":"Output already exists"}) }
                }
                MixedJob::Jpeg(job) if actual.encoder().force_vardct
                    || !matches!(actual.encoder().output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto)
                    || actual.encoder().effort != 7
                    || (actual.threads() != 1 && saved.settings["encoderThreads"] != "auto") => {
                    let reason = "JPEG transcode requires auto depth, effort 7 and one encoder thread.";
                    let name = job.source.file_name().and_then(|s| s.to_str()).unwrap_or("source");
                    Outcome::Failure { error: io::Error::new(io::ErrorKind::Unsupported, reason), record: serde_json::json!({"name":name,"status":"error","message":reason}) }
                }
                MixedJob::Jpeg(job) => match jpeg_batch::execute_job(
                    job,
                    control,
                    &child_cancel,
                    jpeg_tools,
                    timeout,
                    &budget,
                    reserves,
                    &failure,
                    retry,
                    timestamps,
                ).await {
                    Outcome::Success { value, record } => Outcome::Success {
                        value: MixedReceipt::Jpeg(value),
                        record,
                    },
                    Outcome::Skipped { value, record } => Outcome::Skipped {
                        value: MixedReceipt::Jpeg(value),
                        record,
                    },
                    Outcome::Failure { error, record } => Outcome::Failure { error, record },
                    Outcome::Fatal(error) => Outcome::Fatal(error),
                    Outcome::Cancelled => Outcome::Cancelled,
                },
                #[cfg(windows)]
                MixedJob::Raster(job) if matches!(&job.kind, RasterKind::Jfif { .. }) && saved.settings["preset"] == "lossless" && saved.settings["jpegFallback"] == true && saved.settings["assumeUntaggedSrgb"] == true && actual.encoder().distance == 0.0 && actual.encoder().math_mode == "modular" && (1..=9).contains(&actual.encoder().effort) && (actual.threads() == 1 || saved.settings["encoderThreads"] == "auto") && matches!(actual.encoder().output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto) && actual.encoder().force_vardct => {
                    let Some(base) = fallback_base.as_deref() else { return Outcome::Fatal(io::Error::other("Missing JPEG fallback output plan")); };
                    crate::lossless_jfif::execute(job, control, &child_cancel, png_tools, timeout, actual.encoder().effort, &budget, reserves, &failure, retry, timestamps, crate::jfif_lossy::FallbackPlan { base, checkpoint, id: &retry_id, rename_new: saved.settings["existingAction"] == "rename-new" }).await
                }
                MixedJob::Raster(job) if saved.settings["assumeUntaggedSrgb"] != true
                    || (matches!(&job.kind, RasterKind::Jfif { .. }) && saved.settings["preset"] == "lossless" && actual.encoder().math_mode != "modular")
                    || actual.encoder().distance != 0.0 || (actual.encoder().effort != 3 && !(matches!(&job.kind, RasterKind::Jfif { .. }) && saved.settings["preset"] == "lossless" && actual.encoder().math_mode == "modular" && (1..=9).contains(&actual.encoder().effort)))
                    || (actual.threads() != 1 && saved.settings["encoderThreads"] != "auto")
                    || !matches!(actual.encoder().output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto)
                    || (matches!(&job.kind, RasterKind::Jfif { .. }) && !actual.encoder().force_vardct) => {
                    let reason = "BMP/JFIF currently requires assumed sRGB, distance 0, effort 3, auto depth and one thread.";
                    let name = job.source.file_name().and_then(|s| s.to_str()).unwrap_or("source");
                    Outcome::Failure { error: io::Error::new(io::ErrorKind::Unsupported, reason), record: serde_json::json!({"name":name,"status":"error","message":reason}) }
                }
                MixedJob::Raster(job) => match raster_batch::execute(
                    job,
                    control,
                    &child_cancel,
                    png_tools,
                    timeout,
                    actual.encoder().effort,
                    &budget,
                    reserves,
                    &failure,
                    timestamps,
                ).await {
                    Outcome::Success { value, record } => Outcome::Success {
                        value: MixedReceipt::Raster(value),
                        record,
                    },
                    Outcome::Skipped { value, record } => Outcome::Skipped {
                        value: MixedReceipt::Raster(value),
                        record,
                    },
                    Outcome::Failure { error, record } => Outcome::Failure { error, record },
                    Outcome::Fatal(error) => Outcome::Fatal(error),
                    Outcome::Cancelled => Outcome::Cancelled,
                },
                #[cfg(windows)]
                MixedJob::LossyJfif(job) if lossy_jfif_review.is_some() => {
                    let reason = lossy_jfif_review.unwrap();
                    let name = job.source.file_name().and_then(|v| v.to_str()).unwrap_or("source");
                    Outcome::Failure { error:io::Error::new(io::ErrorKind::Unsupported,reason), record:serde_json::json!({"name":name,"status":"error","message":reason}) }
                }
                #[cfg(windows)]
                MixedJob::LossyJfif(job) => match crate::jfif_lossy::execute(job, control, &child_cancel, png_tools, timeout, actual.encoder(), &budget, reserves, &failure, retry, timestamps, comparison.as_mut(), transcode.as_mut(), fallback_base.as_deref().map(|base| crate::jfif_lossy::FallbackPlan {base, checkpoint, id: &retry_id, rename_new: saved.settings["existingAction"] == "rename-new"})).await {
                    Outcome::Success {value,record} => Outcome::Success {value,record},
                    Outcome::Skipped {value,record} => Outcome::Skipped {value,record},
                    Outcome::Failure {error,record} => Outcome::Failure {error,record},
                    Outcome::Fatal(error) => Outcome::Fatal(error),
                    Outcome::Cancelled => Outcome::Cancelled,
                },
                #[cfg(windows)]
                MixedJob::Exr(job) if current_exr_review.is_some() => {
                    { let (reason, issue) = current_exr_review.unwrap(); crate::exr_batch::review(job, reason, Some(issue)) }
                }
                #[cfg(windows)]
                MixedJob::Exr(job) if lossy_exr.is_some() => crate::exr_batch::execute_lossy(job, control, &child_cancel, png_tools, timeout, &budget, reserves, &failure, lossy_exr.unwrap(), comparison.as_mut(), timestamps).await,
                #[cfg(windows)]
                MixedJob::Exr(job) => match crate::exr_batch::execute(
                    job,
                    control,
                    &child_cancel,
                    png_tools,
                    timeout,
                    &budget,
                    reserves,
                    &failure,
                    timestamps,
                ).await {
                    Outcome::Success { value, record } => Outcome::Success {
                        value: MixedReceipt::Exr(value),
                        record,
                    },
                    Outcome::Skipped { value, record } => Outcome::Skipped {
                        value: MixedReceipt::Exr(value),
                        record,
                    },
                    Outcome::Failure { error, record } => Outcome::Failure { error, record },
                    Outcome::Fatal(error) => Outcome::Fatal(error),
                    Outcome::Cancelled => Outcome::Cancelled,
                },
                #[cfg(windows)]
                MixedJob::Avif(job) => {
                    let avif_encoding=crate::avif_executor::AvifEncoding::validate(actual);
                    if avif_encoding.is_err() {
                        let reason="AVIF requires supported lossless or lossy settings, auto depth and one thread.";
                        let name=job.source.file_name().and_then(|s|s.to_str()).unwrap_or("source");
                        Outcome::Failure {error:io::Error::new(io::ErrorKind::Unsupported,reason),record:serde_json::json!({"name":name,"status":"error","message":reason})}
                    } else {
                        match crate::avif_batch::execute(job,control,&child_cancel,png_tools,timeout,avif_encoding.unwrap(),&budget,reserves,&failure,comparison.as_mut(),timestamps).await {
                            Outcome::Success {value,record} => Outcome::Success {value:MixedReceipt::Avif(value),record},
                            Outcome::Skipped {value,record} => Outcome::Skipped {value:MixedReceipt::Avif(value),record},
                            Outcome::Failure {error,record} => Outcome::Failure {error,record},
                            Outcome::Fatal(error) => Outcome::Fatal(error),
                            Outcome::Cancelled => Outcome::Cancelled,
                        }
                    }
                }
                #[cfg(windows)]
                MixedJob::Jxr(job) => {
                    if let Some(reason) = jxr_review { crate::jxr_batch::review(job, reason) }
                    else { crate::jxr_batch::execute(job, control, &child_cancel, png_tools, timeout, jxr_encoding.expect("validated JXR encoding"), choice.and_then(|c| c.color.as_ref()) == Some(&Color::Srgb), &budget, reserves, &failure, comparison.as_mut(), timestamps).await }
                }
                #[cfg(windows)]
                MixedJob::Webp(job) => {
                    let e = actual.encoder();
                    if !actual.assumes_untagged_srgb() || e.distance > 5.0 || !(1..=9).contains(&e.effort) || actual.threads() != 1 || !matches!(e.output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto | crate::encoder_arguments::OutputBitDepth::Bits(8)) {
                        crate::webp_batch::review(job, "WebP currently requires assumed sRGB, distance 0â€“5, effort 1â€“9, 8-bit or auto depth and one thread")
                    } else { crate::webp_batch::execute(job, control, &child_cancel, png_tools, actual, timeout, &budget, reserves, &failure, comparison.as_mut(), timestamps).await }
                }
                #[cfg(windows)]
                MixedJob::Still(job) => crate::still_batch::execute(job, control, &child_cancel, png_tools, actual, timeout, &budget, reserves, &failure, comparison.as_mut(), timestamps).await,
                #[cfg(windows)]
                MixedJob::Tga(job) => {
                    let e = actual.encoder();
                    if !actual.assumes_untagged_srgb() || e.distance > 5.0 || !(1..=9).contains(&e.effort) || actual.threads() != 1 || !matches!(e.output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto | crate::encoder_arguments::OutputBitDepth::Bits(8)) {
                        crate::tga_batch::review(job, "TGA currently requires assumed sRGB, distance 0â€“5, effort 1â€“9, 8-bit or auto depth and one thread")
                    } else { crate::tga_batch::execute(job, control, &child_cancel, png_tools, actual, timeout, &budget, reserves, &failure, comparison.as_mut(), timestamps).await }
                }
                #[cfg(windows)]
                MixedJob::BmpPixel(job) => {
                    let e = actual.encoder();
                    if !actual.assumes_untagged_srgb() || e.distance > 5.0 || !(1..=9).contains(&e.effort) || actual.threads() != 1 || !matches!(e.output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto | crate::encoder_arguments::OutputBitDepth::Bits(8)) {
                        crate::bmp_pixel_batch::review(job, "BMP currently requires assumed sRGB, distance 0â€“5, effort 1â€“9, 8-bit or auto depth and one thread")
                    } else { crate::bmp_pixel_batch::execute(job, control, &child_cancel, png_tools, actual, timeout, &budget, reserves, &failure, comparison.as_mut(), timestamps).await }
                }
                #[cfg(windows)]
                MixedJob::Gif(job) => {
                    let e = actual.encoder();
                    if !actual.assumes_untagged_srgb() || e.distance > 5.0 || !(1..=9).contains(&e.effort) || actual.threads() != 1 || !matches!(e.output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto | crate::encoder_arguments::OutputBitDepth::Bits(8)) {
                        crate::gif_batch::review(job, "GIF currently requires assumed sRGB, distance 0â€“5, effort 1â€“9, 8-bit or auto depth and one thread")
                    } else { crate::gif_batch::execute(job, control, &child_cancel, png_tools, actual, timeout, &budget, reserves, &failure, comparison.as_mut(), timestamps).await }
                }
                #[cfg(windows)]
                MixedJob::Tiff(job) => {
                    let e = actual.encoder();
                    if e.distance > 5.0 || !(1..=9).contains(&e.effort) || actual.threads() != 1 || !matches!(e.output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto | crate::encoder_arguments::OutputBitDepth::Bits(8) | crate::encoder_arguments::OutputBitDepth::Bits(16)) {
                        crate::tiff_batch::review(job, "TIFF requires distance 0â€“5, effort 1â€“9, 8/16-bit or auto depth and one thread")
                    } else { crate::tiff_batch::execute(job, control, &child_cancel, png_tools, actual, timeout, &budget, reserves, &failure, comparison.as_mut(), timestamps).await }
                }
                #[cfg(windows)]
                MixedJob::Heic(job) => {
                    let e = actual.encoder();
                    if !actual.assumes_untagged_srgb() || e.distance > 5.0 || !(1..=9).contains(&e.effort) || actual.threads() != 1 || !matches!(e.output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto | crate::encoder_arguments::OutputBitDepth::Bits(8)) {
                        crate::heic_batch::review(job, "HEIC requires explicit sRGB, distance 0â€“5, effort 1â€“9, 8-bit or auto depth and one thread")
                    } else { crate::heic_batch::execute(job, control, &child_cancel, png_tools, actual, timeout, &budget, reserves, &failure, comparison.as_mut(), timestamps).await }
                }
                MixedJob::IffReview(job) => {
                    if control.is_cancelled()
                        || child_cancel.load(std::sync::atomic::Ordering::Relaxed)
                    {
                        Outcome::Cancelled
                    } else if let Some(alpha) = choice.and_then(|c| c.iff_alpha.as_ref()) {
                        #[cfg(windows)]
                        {
                            if !specialized_encoding_ok || comparison.is_some() {
                                crate::iff_batch::review(job, "IFF RGBA16 requires lossless modular, auto depth, effort 4 and one thread", None)
                            } else {
                                crate::iff_batch::execute_rgba16(job, alpha, choice.and_then(|c| c.color.as_ref()), control, &child_cancel, png_tools, timeout, &budget, reserves, &failure, timestamps).await
                            }
                        }
                        #[cfg(not(windows))]
                        { let _ = alpha; crate::iff_batch::review(job, "IFF conversion requires Windows", None) }
                    } else if let Some((reason, issue)) = current_iff_review {
                        crate::iff_batch::review(job, reason, issue)
                    } else {
                        crate::iff_batch::execute(
                            job,
                            control,
                            &child_cancel,
                            png_tools,
                            actual,
                            timeout,
                            &budget,
                            reserves,
                            &failure,
                            comparison.as_mut(),
                            timestamps,
                        ).await
                    }
                }
                };
                if retry_failed.load(std::sync::atomic::Ordering::Acquire) { return Outcome::Fatal(io::Error::other("Could not durably update the retry destination")); }
                #[cfg(windows)]
                let outcome = match (outcome, transcode) {
                    (Outcome::Failure { record, .. }, Some(jpeg)) if jpeg.occupied && saved.settings["existingAction"] == "skip" =>
                        Outcome::Skipped { value: MixedReceipt::Skipped, record: serde_json::json!({
                            "name":record["name"], "status":"skipped", "outputPath":jpeg.plan.target,
                            "message":"JPEG comparison output already exists"
                        }) },
                    (Outcome::Success { value, mut record }, Some(jpeg)) => {
                        if let Some((smallest_pixel, bytes)) = jpeg.sizes {
                            let pair = comparison.as_ref().and_then(|c| c.sizes);
                            record["nearLosslessBytes"] = serde_json::json!(pair.map_or(smallest_pixel, |p| p.0));
                            if let Some((_, exact)) = pair { record["pixelLosslessBytes"] = serde_json::json!(exact); }
                            record["jpegTranscodeBytes"] = serde_json::json!(bytes);
                            record["comparisonWon"] = serde_json::json!(jpeg.won());
                            record["compareLosslessThresholdPercent"] = serde_json::json!(jpeg.threshold_percent);
                        }
                        Outcome::Success { value, record }
                    }
                    (other, _) => other,
                };
                let outcome = match (outcome, comparison) {
                    (Outcome::Failure { record, .. }, Some(comparison)) if comparison.occupied && saved.settings["existingAction"] == "skip" => {
                        Outcome::Skipped { value: MixedReceipt::Skipped, record: serde_json::json!({
                            "name": record["name"], "status":"skipped", "outputPath": comparison.plan.target,
                            "message": "Lossless comparison output already exists"
                        }) }
                    }
                    (Outcome::Success { value, mut record }, Some(comparison)) if comparison.sizes.is_some() && record["encoding"] != "jpeg-transcode" => {
                        let (near, lossless) = comparison.sizes.unwrap();
                        record["nearLosslessBytes"] = serde_json::json!(near);
                        record["pixelLosslessBytes"] = serde_json::json!(lossless);
                        record["comparisonWon"] = serde_json::json!(comparison.won());
                        record["compareLosslessThresholdPercent"] = serde_json::json!(comparison.threshold_percent);
                        if comparison.won() {
                            record["distance"] = serde_json::json!(0);
                            record["encoding"] = serde_json::json!("pixel-lossless");
                            #[cfg(windows)]
                            if matches!(&value, MixedReceipt::LossyJfif(_)) { record["outputBitDepth"] = serde_json::json!("auto"); }
                            if fixed_lossless_effort { record["effort"] = serde_json::json!(4); }
                        }
                        let value = if comparison.won() && !matches!(value, MixedReceipt::PngLosslessComparison(_)) {
                            MixedReceipt::PixelLosslessComparison(Box::new(value))
                        } else { value };
                        Outcome::Success { value, record }
                    }
                    (outcome, _) => outcome,
                };
                record_outcome_retention(outcome, saved.settings["keepOriginalIfNotSmaller"] == true,auto_move)
        };
        checkpointed_batch::run_phased_observed(
            items,
            cpu.workers,
            control,
            checkpoint,
            |job: MixedJob, _| {
                #[cfg(windows)]
                {
                    // Every supported conversion carries its durable journal
                    // as the second resource path. Keep it available while
                    // decoder intermediates are created as well as for JXLs.
                    let journal = job.paths().get(1).cloned();
                    let plan = replacements.get(job.id()).cloned();
                    let prepared = crate::output_collision::scoped(plan.as_ref(), || {
                        staging.prepare(job.source().to_owned(), journal, || crate::publication_phase::prepare(execute(job)))
                    });
                    return prepared.map(|pending| (pending, plan));
                }
                #[cfg(not(windows))]
                crate::publication_phase::prepare(execute(job)).map(|pending| (pending, None))
            },
            |_, (pending, plan), _| crate::output_collision::scoped(plan.as_ref(), || {
                crate::publication_phase::publish(pending)
            }),
            observer,
        )
    })
    .map_err(io::Error::other)?;
    let resource_error = failure
        .into_inner()
        .map_err(|_| io::Error::other("Resource monitor state unavailable"))?;
    #[cfg(windows)]
    let cleanup_warning = staging.finish();
    #[cfg(not(windows))]
    let cleanup_warning = None;
    Ok(MixedReport {
        results,
        resource_error,
        cleanup_warning,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        collections::{BTreeMap, HashMap},
        fs,
    };
    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0, 0, 0, 12,
        73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0,
        0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    #[test]
    fn retention_rule_matches_equal_and_larger_only_when_enabled() {
        for (input, output, enabled, expected) in [
            (20, 19, true, false),
            (20, 20, true, true),
            (20, 21, true, true),
            (20, 21, false, false),
        ] {
            let mut record = serde_json::json!({"name":"file","status":"success"});
            record_retention(&mut record, enabled, Some((input, output)));
            assert_eq!(record["keepOriginalIfNotSmallerMatched"], expected);
            assert_eq!(record["outputNotSmaller"], output >= input);
            assert_eq!(record["originalAction"], "kept");
        }
        let mut skipped = serde_json::json!({"name":"file","status":"skipped"});
        record_retention(&mut skipped, true, None);
        assert!(skipped.get("outputNotSmaller").is_none());
    }
    #[test]
    fn mixed_real_jobs_share_checkpoint_and_preserve_originals() {
        check_mixed_real_jobs(false);
    }

    #[test]
    fn changed_source_fails_individually_while_other_file_converts() {
        check_mixed_real_jobs(true);
    }

    fn check_mixed_real_jobs(change_jpeg: bool) {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (magick, encoder, decoder, inspector) = (
            bin.join("imagemagick/magick.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if [&magick, &encoder, &decoder, &inspector]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-mixed-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let png = root.join("input.png");
        let jpg = root.join("photo.jpg");
        fs::write(&png, PNG).unwrap();
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "4x4".into(),
                "xc:red".into(),
                jpg.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let original = fs::read(&jpg).unwrap();
        let (a, b) = (
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
        );
        let pa = SourceSnapshot::capture(&png, &cancel).unwrap().identity;
        let pb = SourceSnapshot::capture(&jpg, &cancel).unwrap().identity;
        let checkpoint = QueueCheckpoint::new(root.join("checkpoint.json"));
        let ia = serde_json::to_value(&pa).unwrap();
        let ib = serde_json::to_value(&pb).unwrap();
        let mut settings =
            serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap();
        settings["originalAction"] = json!("keep");
        settings["protectedOriginalAction"] = json!("keep");
        settings["keepOriginalIfNotSmaller"] = json!(false);
        settings["outputMode"] = json!("original");
        settings["existingAction"] = json!("skip");
        settings["appendNames"] = json!(false);
        settings["copyOutputCreationTime"] = json!(false);
        settings["copyOutputModifiedTime"] = json!(false);
        settings["distance"] = json!(0);
        settings["effort"] = json!(7);
        settings["mathMode"] = json!("modular");
        settings["forceVardct"] = json!(false);
        settings["encoderThreads"] = json!(1);
        settings["encoderTimeoutMinutes"] = json!(1);
        checkpoint
            .begin(crate::checkpoint::Checkpoint {
                version: 1,
                settings,
                files: vec![json!({"id":a,"path":png}), json!({"id":b,"path":jpg})],
                states: [
                    (a.clone(), QueueState::Pending),
                    (b.clone(), QueueState::Pending),
                ]
                .into(),
                modified: BTreeMap::new(),
                results: BTreeMap::new(),
                identities: [(a.clone(), ia), (b.clone(), ib)].into(),
            })
            .unwrap();
        let jobs = vec![
            MixedJob::Png(PngJob {
                id: a.clone(),
                source: png.clone(),
                expected_identity: pa,
                destination: root.join("input.jxl"),
                journal_dir: root.join("journal"),
            }),
            MixedJob::Jpeg(JpegJob {
                id: b.clone(),
                source: jpg.clone(),
                expected_identity: pb,
                destination: root.join("photo.jxl"),
                journal_dir: root.join("journal"),
                reconstruction_root: root.clone(),
            }),
        ];
        let authorized: HashMap<_, _> = [(a.clone(), png.clone()), (b.clone(), jpg.clone())].into();
        let mut events = Vec::new();
        let mut encoder_settings = PngEncoding::default().encoder().clone();
        encoder_settings.effort = 7;
        let encoding = PngEncoding::new(encoder_settings, 1)
            .unwrap()
            .with_untagged_srgb(true);
        let wrong_settings = run_resolved(
            |id| {
                authorized
                    .get(id)
                    .cloned()
                    .ok_or_else(|| io::Error::other("unauthorized"))
            },
            jobs.clone(),
            2,
            &BatchControl::new(),
            &checkpoint,
            &Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &JpegTools {
                encoder: &encoder,
                decoder: &decoder,
            },
            &cancel,
            Duration::from_secs(60),
            ResourceReserves::default(),
            &PngEncoding::default(),
            |_| {},
        );
        assert!(wrong_settings.is_err());
        let unauthorized = run_resolved(
            |_| {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "not in catalog",
                ))
            },
            jobs.clone(),
            2,
            &BatchControl::new(),
            &checkpoint,
            &Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &JpegTools {
                encoder: &encoder,
                decoder: &decoder,
            },
            &cancel,
            Duration::from_secs(60),
            ResourceReserves::default(),
            &encoding,
            |_| {},
        );
        assert!(unauthorized.is_err());
        assert_eq!(
            checkpoint.read().unwrap().unwrap().states[&a],
            QueueState::Pending
        );
        let mut final_jpeg = original.clone();
        if change_jpeg {
            final_jpeg.push(0);
            fs::write(&jpg, &final_jpeg).unwrap();
        }
        let report = run_resolved(
            |id| {
                authorized
                    .get(id)
                    .cloned()
                    .ok_or_else(|| io::Error::other("unauthorized"))
            },
            jobs,
            2,
            &BatchControl::new(),
            &checkpoint,
            &Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &JpegTools {
                encoder: &encoder,
                decoder: &decoder,
            },
            &cancel,
            Duration::from_secs(60),
            ResourceReserves::default(),
            &encoding,
            |e| {
                if matches!(e, BatchEvent::Staging { completed: 2, total: 2 }) {
                    let saved = checkpoint.read().unwrap().unwrap();
                    assert_eq!(saved.states[&a], QueueState::Active);
                    assert_eq!(saved.states[&b], if change_jpeg { QueueState::Failed } else { QueueState::Active });
                    assert!(!root.join("input.jxl").exists());
                    assert!(!root.join("photo.jxl").exists());
                }
                events.push(e)
            },
        )
        .unwrap();
        assert!(!report.results.cancelled);
        assert!(report.resource_error.is_none());
        assert!(matches!(
            report.results.items[0],
            Some(crate::batch_scheduler::JobResult::Success(
                Completed::Success(MixedReceipt::Png(Some(_)))
            ))
        ));
        if change_jpeg {
            assert!(matches!(report.results.items[1], Some(crate::batch_scheduler::JobResult::Failure(_))));
        } else {
            assert!(matches!(report.results.items[1], Some(crate::batch_scheduler::JobResult::Success(Completed::Success(MixedReceipt::Jpeg(_))))));
        }
        let saved = checkpoint.read().unwrap().unwrap();
        assert_eq!(saved.states[&a], QueueState::Succeeded);
        assert_eq!(saved.states[&b], if change_jpeg { QueueState::Failed } else { QueueState::Succeeded });
        assert_eq!(fs::read(png).unwrap(), PNG);
        assert_eq!(fs::read(jpg).unwrap(), final_jpeg);
        assert!(root.join("input.jxl").exists());
        assert_eq!(root.join("photo.jxl").exists(), !change_jpeg);
        assert!(events.contains(&BatchEvent::Staging { completed: 2, total: 2 }));
        let intents: Vec<crate::output_commit::CommitIntent> = fs::read_dir(root.join("journal")).unwrap()
            .filter_map(|entry| {
                let path = entry.unwrap().path();
                path.to_string_lossy().ends_with(".intent.json").then(|| {
                    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap()
                })
            }).collect();
        assert_eq!(intents.len(), if change_jpeg { 1 } else { 2 });
        let batch = intents[0].stage.parent().unwrap();
        assert_eq!(batch.parent().unwrap(), crate::output_transaction::drive_root(&root).unwrap().join("_JXLBC_Temp"));
        if !change_jpeg { assert_eq!(intents[1].stage.parent().unwrap(), batch); }
        assert!(!batch.exists(), "empty batch folder should have been removed");
        assert!(matches!(
            events.first(),
            Some(BatchEvent::Started { total: 2 })
        ));
        assert!(matches!(
            events.last(),
            Some(BatchEvent::Finished { completed: 2, .. })
        ));
        fs::remove_dir_all(root).unwrap();
    }
}
