//! Private authorized preflight for the experimental mixed batch. No IPC.
use crate::{
    batch_scheduler::{BatchControl, BatchEvent},
    batch_service::PngBatchSettings,
    checkpoint::{Checkpoint, QueueCheckpoint, QueueState},
    drop_intake::DropState,
    jpeg_batch::{JpegJob, JpegTools},
    mixed_batch::{self, MixedJob, MixedReport},
    pixel_conversion::Tools,
    png_batch::PngJob,
    raster_batch::{RasterJob, RasterKind},
    settings::Settings,
    source_identity::SourceSnapshot,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
#[cfg(all(test, windows))]
#[path = "mixed_exr_service_tests.rs"]
mod mixed_exr_service_tests;
#[cfg(all(test, windows))]
#[path = "mixed_heic_tests.rs"]
mod mixed_heic_tests;
#[cfg(all(test, windows))]
#[path = "mixed_jxr_tests.rs"]
mod mixed_jxr_tests;
#[cfg(all(test, windows))]
#[path = "mixed_lossy_tests.rs"]
mod mixed_lossy_tests;
#[cfg(all(test, windows))]
#[path = "mixed_png_depth_tests.rs"]
mod mixed_png_depth_tests;
#[cfg(all(test, windows))]
#[path = "mixed_webp_tests.rs"]
mod mixed_webp_tests;

#[cfg(all(test, windows))]
fn assert_batch_scratch_removed(root: &Path) {
    assert_scratch_batches_removed(root, 1);
}

#[cfg(all(test, windows))]
fn assert_scratch_batches_removed(root: &Path, expected: usize) {
    let mut batches = HashSet::new();
    for entry in std::fs::read_dir(root.join("journal")).unwrap() {
        let path = entry.unwrap().path();
        if !path.to_string_lossy().ends_with(".intent.json") {
            continue;
        }
        let intent = crate::output_commit::review_intent(&path).unwrap().intent;
        let batch = intent.stage.parent().unwrap();
        assert_eq!(batch.parent().unwrap(), crate::output_transaction::drive_root(&intent.source).unwrap().join("_JXLBC_Temp"));
        assert!(!batch.try_exists().unwrap(), "Retained batch directory {}", batch.display());
        batches.insert(batch.to_owned());
    }
    assert_eq!(batches.len(), expected);
    assert!(!std::fs::read_dir(root).unwrap().any(|entry| entry.unwrap().file_name().to_string_lossy().starts_with("jxl-archive-create-")));
}

/// Journal paths and tool executables must be app-owned/trusted. Never deletes,
/// moves or archives sources. Any prior checkpoint requires explicit review.
pub fn run<G: FnMut(BatchEvent)>(
    catalog: &DropState,
    ids: &[String],
    global: &Settings,
    checkpoint_path: PathBuf,
    journal: &Path,
    reconstruction_root: &Path,
    reference_decoder: &Path,
    png_tools: &Tools<'_>,
    jpeg_tools: &JpegTools<'_>,
    control: &BatchControl,
    cancel: &AtomicBool,
    event: G,
) -> io::Result<MixedReport> {
    let mut event = event;
    run_observed(
        catalog,
        ids,
        global,
        &crate::per_file_settings::Choices::default(),
        checkpoint_path,
        journal,
        reconstruction_root,
        reference_decoder,
        png_tools,
        jpeg_tools,
        control,
        cancel,
        |notice| {
            if let crate::checkpointed_batch::CheckpointNotice::Progress(next) = notice {
                event(next)
            }
        },
    )
}

#[cfg(windows)]
fn enforce_recovery_policy_before_planning(
    catalog: &DropState,
    ids: &[String],
    settings: &Settings,
    history: &std::collections::HashMap<(String, String), crate::source_identity::SourceIdentity>,
) -> io::Result<()> {
    let value = serde_json::to_value(settings).map_err(io::Error::other)?;
    if history.is_empty() || crate::batch_adapter::recovered_policy_is_safe(&value) {
        return Ok(());
    }
    for id in ids {
        let (path, direct) = catalog.resolve_bound(id).map_err(io::Error::other)?;
        let key = crate::source_identity::catalog_identity_key(&path)?;
        if direct.is_some() || history.contains_key(&key) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                crate::batch_adapter::RECOVERED_POLICY_ERROR,
            ));
        }
    }
    Ok(())
}

pub fn run_observed<
    G: for<'a> FnMut(
        crate::checkpointed_batch::CheckpointNotice<'a, crate::mixed_batch::MixedReceipt, io::Error>,
    ),
>(
    catalog: &DropState,
    ids: &[String],
    global: &Settings,
    choices: &crate::per_file_settings::Choices,
    checkpoint_path: PathBuf,
    journal: &Path,
    reconstruction_root: &Path,
    reference_decoder: &Path,
    png_tools: &Tools<'_>,
    jpeg_tools: &JpegTools<'_>,
    control: &BatchControl,
    cancel: &AtomicBool,
    observer: G,
) -> io::Result<MixedReport> {
    #[cfg(windows)]
    let grants = catalog.output_grants();
    #[cfg(windows)]
    let relative = |id: &str| {
        catalog
            .resolve_queue_entry(id)
            .map(|(_, relative)| relative)
            .map_err(io::Error::other)
    };
    #[cfg(windows)]
    let expected = |id: &str| catalog.resolve_bound(id).map_err(io::Error::other);
    #[cfg(windows)]
    let recovered_history = catalog.recovered_history().map_err(io::Error::other)?;
    #[cfg(windows)]
    enforce_recovery_policy_before_planning(catalog, ids, global, &recovered_history)?;
    #[cfg(windows)]
    return run_resolved_observed_with_layout(
        |id| catalog.resolve_id(id).map_err(io::Error::other),
        Some(&relative),
        Some(&grants),
        Some(&expected),
        Some(&recovered_history),
        ids,
        global,
        choices,
        checkpoint_path,
        journal,
        reconstruction_root,
        reference_decoder,
        png_tools,
        jpeg_tools,
        control,
        cancel,
        false,
        observer,
    );
    #[cfg(not(windows))]
    run_resolved_observed(
        |id| catalog.resolve_id(id).map_err(io::Error::other),
        ids,
        global,
        choices,
        checkpoint_path,
        journal,
        reconstruction_root,
        reference_decoder,
        png_tools,
        jpeg_tools,
        control,
        cancel,
        observer,
    )
}

/// Private opt-in; preserves the original policy in the durable checkpoint.
#[cfg(windows)]
pub(crate) fn run_observed_auto<
    G: for<'a> FnMut(
        crate::checkpointed_batch::CheckpointNotice<'a, crate::mixed_batch::MixedReceipt, io::Error>,
    ),
>(
    catalog: &DropState,
    ids: &[String],
    global: &Settings,
    choices: &crate::per_file_settings::Choices,
    checkpoint_path: PathBuf,
    journal: &Path,
    reconstruction_root: &Path,
    reference_decoder: &Path,
    png_tools: &Tools<'_>,
    jpeg_tools: &JpegTools<'_>,
    control: &BatchControl,
    cancel: &AtomicBool,
    observer: G,
) -> io::Result<MixedReport> {
    let grants = catalog.output_grants();
    let relative = |id: &str| {
        catalog
            .resolve_queue_entry(id)
            .map(|(_, relative)| relative)
            .map_err(io::Error::other)
    };
    let expected = |id: &str| catalog.resolve_bound(id).map_err(io::Error::other);
    let recovered_history = catalog.recovered_history().map_err(io::Error::other)?;
    enforce_recovery_policy_before_planning(catalog, ids, global, &recovered_history)?;
    run_resolved_observed_with_layout(
        |id| catalog.resolve_id(id).map_err(io::Error::other),
        Some(&relative),
        Some(&grants),
        Some(&expected),
        Some(&recovered_history),
        ids,
        global,
        choices,
        checkpoint_path,
        journal,
        reconstruction_root,
        reference_decoder,
        png_tools,
        jpeg_tools,
        control,
        cancel,
        true,
        observer,
    )
}

fn run_resolved<F: Fn(&str) -> io::Result<PathBuf>, G: FnMut(BatchEvent)>(
    resolve: F,
    ids: &[String],
    global: &Settings,
    checkpoint_path: PathBuf,
    journal: &Path,
    reconstruction_root: &Path,
    reference_decoder: &Path,
    png_tools: &Tools<'_>,
    jpeg_tools: &JpegTools<'_>,
    control: &BatchControl,
    cancel: &AtomicBool,
    mut event: G,
) -> io::Result<MixedReport> {
    run_resolved_observed(
        resolve,
        ids,
        global,
        &crate::per_file_settings::Choices::default(),
        checkpoint_path,
        journal,
        reconstruction_root,
        reference_decoder,
        png_tools,
        jpeg_tools,
        control,
        cancel,
        |notice| {
            if let crate::checkpointed_batch::CheckpointNotice::Progress(next) = notice {
                event(next)
            }
        },
    )
}
fn run_resolved_observed<
    F: Fn(&str) -> io::Result<PathBuf>,
    G: for<'a> FnMut(
        crate::checkpointed_batch::CheckpointNotice<'a, crate::mixed_batch::MixedReceipt, io::Error>,
    ),
>(
    resolve: F,
    ids: &[String],
    global: &Settings,
    choices: &crate::per_file_settings::Choices,
    checkpoint_path: PathBuf,
    journal: &Path,
    reconstruction_root: &Path,
    reference_decoder: &Path,
    png_tools: &Tools<'_>,
    jpeg_tools: &JpegTools<'_>,
    control: &BatchControl,
    cancel: &AtomicBool,
    observer: G,
) -> io::Result<MixedReport> {
    run_resolved_observed_with_layout(
        resolve,
        None,
        None,
        None,
        None,
        ids,
        global,
        choices,
        checkpoint_path,
        journal,
        reconstruction_root,
        reference_decoder,
        png_tools,
        jpeg_tools,
        control,
        cancel,
        false,
        observer,
    )
}
/// Independent reads only. Output reservations and all writes stay in queue order.
/// Stop assigning work after an error, but finish earlier reads so the first
/// failure reported is deterministic regardless of worker completion order.
pub(crate) fn prepare_in_order<T: Sync, U: Send>(
    items: &[T],
    control: &BatchControl,
    cancel: &AtomicBool,
    prepare: impl Fn(&T) -> io::Result<U> + Sync,
) -> io::Result<Vec<U>> {
    prepare_in_order_observed(items, control, cancel, prepare, |_, _| {})
}

fn prepare_in_order_observed<T: Sync, U: Send>(
    items: &[T], control: &BatchControl, cancel: &AtomicBool,
    prepare: impl Fn(&T) -> io::Result<U> + Sync,
    mut progress: impl FnMut(usize, usize),
) -> io::Result<Vec<U>> {
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4)
        .min(items.len());
    let read = |item: &T| {
        if control.is_cancelled() || cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch preparation cancelled",
            ));
        }
        prepare(item)
    };
    if workers <= 1 {
        return items.iter().enumerate().map(|(index, item)| {
            let result = read(item);
            progress(index + 1, items.len());
            result
        }).collect();
    }
    let pending = std::sync::Mutex::new(items.iter().enumerate());
    let stopped = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let mut threads = Vec::with_capacity(workers);
        let (sender, receiver) = std::sync::mpsc::channel();
        for _ in 0..workers {
            let sender = sender.clone();
            let pending = &pending;
            let stopped = &stopped;
            let read = &read;
            threads.push(std::thread::Builder::new().spawn_scoped(scope, move || {
                let mut completed = Vec::new();
                while !stopped.load(Ordering::Acquire) {
                    let Some((index, item)) = pending.lock().unwrap().next() else {
                        break;
                    };
                    let result = read(item);
                    if result.is_err() {
                        stopped.store(true, Ordering::Release);
                    }
                    completed.push((index, result));
                    let _ = sender.send(());
                }
                completed
            })?);
        }
        drop(sender);
        for (index, _) in receiver.iter().enumerate() {
            progress(index + 1, items.len());
        }
        let mut results = Vec::with_capacity(items.len());
        for thread in threads {
            results.extend(
                thread
                    .join()
                    .map_err(|_| io::Error::other("Batch preparation worker failed"))?,
            );
        }
        results.sort_unstable_by_key(|(index, _)| *index);
        results.into_iter().map(|(_, result)| result).collect()
    })
}

struct ResolvedInput<'a> {
    id: &'a String,
    source: PathBuf,
    relative: PathBuf,
    recovered_identity: Option<crate::source_identity::SourceIdentity>,
    extension: String,
}

fn run_resolved_observed_with_layout<
    F: Fn(&str) -> io::Result<PathBuf>,
    G: for<'a> FnMut(
        crate::checkpointed_batch::CheckpointNotice<'a, crate::mixed_batch::MixedReceipt, io::Error>,
    ),
>(
    resolve: F,
    resolve_relative: Option<&dyn Fn(&str) -> io::Result<PathBuf>>,
    output_grants: Option<&crate::output_directory_grants::OutputDirectoryGrants>,
    resolve_bound: Option<
        &dyn Fn(&str) -> io::Result<(PathBuf, Option<crate::source_identity::SourceIdentity>)>,
    >,
    recovered_history: Option<
        &std::collections::HashMap<(String, String), crate::source_identity::SourceIdentity>,
    >,
    ids: &[String],
    global: &Settings,
    choices: &crate::per_file_settings::Choices,
    checkpoint_path: PathBuf,
    journal: &Path,
    reconstruction_root: &Path,
    reference_decoder: &Path,
    png_tools: &Tools<'_>,
    jpeg_tools: &JpegTools<'_>,
    control: &BatchControl,
    cancel: &AtomicBool,
    allow_private_auto_move: bool,
    mut observer: G,
) -> io::Result<MixedReport> {
    if ids.is_empty()
        || ids.len() > 10_000
        || !checkpoint_path.is_absolute()
        || !journal.is_absolute()
        || !reconstruction_root.is_absolute()
        || !reference_decoder.is_absolute()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid mixed batch request",
        ));
    }
    if control.is_cancelled() || cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Batch cancelled before acceptance",
        ));
    }
    choices
        .validate(ids)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    if choices.selections.values().any(Option::is_some)
        || choices.identities.iter().any(|(id, value)| {
            value.is_some()
                && choices.colors.get(id).and_then(|v| v.as_ref()).is_none()
                && choices.encoding.get(id).and_then(|v| v.as_ref()).is_none()
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Unsupported per-file settings",
        ));
    }

    #[cfg(windows)]
    let settings = if allow_private_auto_move {
        crate::original_auto_move::AutomaticMovePolicy::from_settings_allow_archive(global)?;
        let mut value = serde_json::to_value(global).map_err(io::Error::other)?;
        value["originalAction"] = "keep".into();
        value["protectedOriginalAction"] = "keep".into();
        let encoding_only = Settings::parse(value).map_err(io::Error::other)?;
        PngBatchSettings::from_global_mixed(&encoding_only)?
    } else {
        PngBatchSettings::from_global_mixed(global)?
    };
    #[cfg(not(windows))]
    let settings = if allow_private_auto_move {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Automatic original actions require Windows",
        ));
    } else {
        PngBatchSettings::from_global_mixed(global)?
    };
    let (workers, timeout, reserves, encoding) = settings.parts();
    let checkpoint = QueueCheckpoint::new(checkpoint_path);
    if checkpoint.read()?.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Review the existing checkpoint first",
        ));
    }
    let (mut unique_ids, mut sources, mut outputs) =
        (HashSet::new(), HashSet::new(), HashSet::new());
    let raw_settings = serde_json::to_value(global).map_err(io::Error::other)?;
    let specific = raw_settings["outputMode"] == "specific";
    let output_root = PathBuf::from(raw_settings["outputDir"].as_str().unwrap_or(""));
    let _root_guard = if specific {
        if resolve_relative.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Source layout is not authorized",
            ));
        }
        Some(
            output_grants
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "Choose an output folder using the native picker",
                    )
                })?
                .authorize(&output_root)?,
        )
    } else {
        None
    };
    let mut prepared_outputs = std::collections::HashMap::new();
    let rename_new = raw_settings["existingAction"] == "rename-new";
    let replace = matches!(raw_settings["existingAction"].as_str(), Some("overwrite" | "rename-old"));
    let mut replacements = crate::output_collision::Planner::default();
    let customized_output = raw_settings["outputMode"] != "original"
        || rename_new
        || raw_settings["appendNames"] != false
        || raw_settings["outputPrefix"] != ""
        || raw_settings["outputSuffix"] != "";
    #[cfg(windows)]
    let mut output_guards = std::collections::HashMap::new();
    let (mut files, mut states, mut identities, mut jobs) =
        (Vec::new(), BTreeMap::new(), BTreeMap::new(), Vec::new());
    let mut inputs = Vec::with_capacity(ids.len());
    for id in ids {
        if control.is_cancelled() || cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled before acceptance",
            ));
        }
        if uuid::Uuid::parse_str(id).is_err() || !unique_ids.insert(id.clone()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid or duplicate catalog ID",
            ));
        }
        let (source, recovered_identity) = if let Some(get) = resolve_bound {
            get(id)?
        } else {
            (resolve(id)?, None)
        };
        if !source.is_absolute() || !sources.insert(source.to_string_lossy().to_lowercase()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid or duplicate source",
            ));
        }
        let extension = source
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let relative = if specific {
            resolve_relative.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Source layout is not authorized",
                )
            })?(id)?
        } else {
            PathBuf::new()
        };
        inputs.push(ResolvedInput {
            id,
            source,
            relative,
            recovered_identity,
            extension,
        });
    }
    if raw_settings["noise"] == true && inputs.iter().any(|input| !matches!(input.extension.as_str(), "png" | "jpg" | "jpeg" | "jpe" | "jfif")) {
        return Err(io::Error::new(io::ErrorKind::Unsupported,
            "Photon noise is currently supported for PNG and JPEG input only."));
    }
    let effective_jpeg = |id: &str| choices.encoding.get(id).and_then(Option::as_ref)
        .map_or_else(|| encoding.encoder().clone(), |v| v.apply_to(encoding.encoder()));
    if raw_settings["noise"] == true && inputs.iter().any(|input|
        matches!(input.extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif")
            && !effective_jpeg(input.id).needs_jpeg_pixel_encoding()) {
        return Err(io::Error::new(io::ErrorKind::Unsupported,
            "Photon noise requires JPEG pixel re-encoding."));
    }
    observer(crate::checkpointed_batch::CheckpointNotice::Progress(
        crate::batch_scheduler::BatchEvent::Preparing { completed: 0, total: inputs.len() },
    ));
    let plans = prepare_in_order_observed(&inputs, control, cancel, |input| {
        let ResolvedInput {
            id,
            source,
            relative,
            recovered_identity,
            extension,
        } = input;
        let id = *id;
        let is_jpeg = matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif");
        let is_avif = extension == "avif";
        let is_tiff = matches!(extension.as_str(), "tif" | "tiff");
        let is_jxr = matches!(extension.as_str(), "jxr" | "wdp" | "hdp");
        let unsupported = crate::still_format::coder(extension).is_none()
            && !is_jpeg
            && !is_tiff
            && !is_jxr
            && !matches!(
                extension.as_str(),
                "png" | "jxl" | "bmp" | "gif" | "exr" | "iff" | "avif" | "webp" | "tga" | "icb" | "vda" | "vst" | "heic" | "heif"
            );
        if unsupported && !crate::input_validation::is_supported(source) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Input format is not catalog-supported",
            ));
        }
        if is_jxr && customized_output {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Custom output naming is not supported for this format",
            ));
        }
        // When naming reads the source, lock the entire path before the
        // first hash. Check the same handle again after reading the header
        // because writable mappings can outlive their original handle.
        #[cfg(windows)]
        let pin = if extension == "png" || is_tiff || (is_avif && customized_output) {
            let parent = source
                .parent()
                .ok_or_else(|| io::Error::other("Missing source parent"))?;
            let directory = crate::output_commit::journal_io::LockedDirectory::open(parent)?;
            let file = directory.read_locked(source)?;
            Some((directory, file))
        } else {
            None
        };
        #[cfg(windows)]
        let identity = if let Some((_, file)) = &pin {
            crate::source_identity::fingerprint(file, cancel)?
        } else {
            SourceSnapshot::capture(source, cancel)?.identity
        };
        #[cfg(not(windows))]
        let snapshot = SourceSnapshot::capture(source, cancel)?;
        #[cfg(not(windows))]
        let identity = snapshot.identity.clone();
        let recovered_alias = recovered_history
            .and_then(|history| history.get(&(identity.device.clone(), identity.inode.clone())));
        if recovered_identity.is_some() || recovered_alias.is_some() {
            if !crate::batch_adapter::recovered_policy_is_safe(&raw_settings) {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    crate::batch_adapter::RECOVERED_POLICY_ERROR,
                ));
            }
        }
        if let Some(expected) = recovered_identity.as_ref().or(recovered_alias) {
            if identity != *expected {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Recovered source changed; review it again.",
                ));
            }
        }
        #[cfg(windows)]
        let avif_depth = if is_avif && customized_output {
            let decoder = png_tools
                .decoder
                .parent()
                .ok_or_else(|| io::Error::other("Encoder directory missing"))?
                .join("avifdec.exe");
            let args = [
                "--jobs".into(),
                "1".into(),
                "--size-limit".into(),
                "1048576".into(),
                "--dimension-limit".into(),
                "16384".into(),
                "--info".into(),
                "--".into(),
                source.as_os_str().to_owned(),
            ];
            let hint = crate::process_runner::run_tool_binary_limited(
                &decoder,
                &args,
                cancel,
                std::time::Duration::from_secs(10),
                64_000,
                512 * 1024 * 1024,
            )
            .ok()
            .and_then(|(out, err)| {
                crate::avif_validation::reported_source_depth(&format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out),
                    err
                ))
            });
            if cancel.load(Ordering::Acquire) || control.is_cancelled() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Batch cancelled before acceptance",
                ));
            }
            Some(hint.unwrap_or(8))
        } else {
            None
        };
        #[cfg(not(windows))]
        let avif_depth: Option<u8> = None;
        let base = if unsupported {
            source.clone()
        } else if matches!(extension.as_str(), "png" | "jxl") || is_jpeg {
            crate::mixed_output_plan::base_with_relative(
                source,
                global,
                choices.encoding.get(id).and_then(|v| v.as_ref()),
                relative,
            )?
        } else if customized_output {
            crate::mixed_output_plan::base_with_review_and_avif_depth(
                source,
                global,
                choices.encoding.get(id).and_then(|v| v.as_ref()),
                choices.colors.get(id).and_then(|v| v.as_ref()),
                choices.iff_alpha.get(id).and_then(|v| v.as_ref()),
                relative,
                avif_depth,
            )?
        } else {
            source.with_extension("jxl")
        };
        #[cfg(windows)]
        if let Some((_, file)) = &pin {
            if crate::source_identity::fingerprint(file, cancel)? != identity {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Source changed while planning output",
                ));
            }
        }
        #[cfg(not(windows))]
        if extension == "png" {
            snapshot.assert_unchanged(cancel)?;
        }
        Ok((identity, base, avif_depth, unsupported))
    }, |completed, total| {
        let interval = (total / 20).max(1);
        if completed == total || completed % interval == 0 {
            observer(crate::checkpointed_batch::CheckpointNotice::Progress(
                crate::batch_scheduler::BatchEvent::Preparing { completed, total },
            ));
        }
    })?;
    for (input, (identity, base, avif_depth, unsupported)) in inputs.into_iter().zip(plans) {
        if control.is_cancelled() || cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Batch cancelled before acceptance",
            ));
        }
        let ResolvedInput {
            id,
            source,
            relative,
            extension,
            ..
        } = input;
        let is_jpeg = matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif");
        let is_bmp = extension == "bmp";
        let is_gif = extension == "gif";
        let is_exr = extension == "exr";
        let is_iff = extension == "iff";
        let is_avif = extension == "avif";
        let is_jxr = matches!(extension.as_str(), "jxr" | "wdp" | "hdp");
        let is_webp = extension == "webp";
        let is_tga = matches!(extension.as_str(), "tga" | "icb" | "vda" | "vst");
        let is_tiff = matches!(extension.as_str(), "tif" | "tiff");
        let is_heic = matches!(extension.as_str(), "heic" | "heif");
        let jpeg = is_jpeg.then(|| effective_jpeg(id));
        let is_jfif = jpeg.as_ref().is_some_and(|v| v.needs_jpeg_pixel_encoding());
        let is_lossy_jfif = is_jfif && jpeg.as_ref().is_some_and(|v| v.distance > 0.0);
        let is_transcode = is_jpeg && !is_jfif;
        if !unsupported && specific && !prepared_outputs.contains_key(&relative) {
            let prepared = output_grants
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::PermissionDenied, "Missing output grant")
                })?
                .prepare(&output_root, &relative)?;
            if base.parent() != Some(prepared.directory.as_path()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Output escapes selected folder",
                ));
            }
            prepared_outputs.insert(relative.clone(), prepared);
        }
        if !unsupported && raw_settings["outputMode"] == "subfolder" {
            #[cfg(windows)]
            {
                let parent = source
                    .parent()
                    .ok_or_else(|| io::Error::other("Missing source parent"))?;
                let target = base
                    .parent()
                    .ok_or_else(|| io::Error::other("Missing output parent"))?;
                if !output_guards.contains_key(target) {
                    let parent_guard =
                        crate::output_commit::journal_io::LockedDirectory::open(parent)?;
                    match std::fs::create_dir(target) {
                        Ok(()) => (),
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                        Err(e) => return Err(e),
                    }
                    let target_guard =
                        crate::output_commit::journal_io::LockedDirectory::open(target)?;
                    output_guards.insert(target.to_owned(), (parent_guard, target_guard));
                }
            }
            #[cfg(not(windows))]
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Safe output folder creation requires Windows",
            ));
        }
        let destination = if unsupported {
            source.clone()
        } else {
            crate::mixed_output_plan::choose(&base, rename_new, &mut outputs)?
        };
        if extension == "jxl" && destination.to_string_lossy().eq_ignore_ascii_case(&source.to_string_lossy()) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "JXL output cannot replace its source; choose Rename new or another output folder."));
        }
        if (extension == "jxl" || (is_lossy_jfif && raw_settings["compareJpegTranscode"] == true)) && destination.try_exists()? {
            let target = SourceSnapshot::capture(&destination, cancel)?.identity;
            if target.device == identity.device && target.inode == identity.inode {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "JXL output cannot replace its source; choose Rename new or another output folder."));
            }
        }
        let per_file = choices.encoding.get(id).and_then(|v| v.as_ref());
        let compare = crate::near_comparison::enabled(&raw_settings, per_file)
            && (!is_jpeg || is_lossy_jfif);
        let lossless_plan = if compare && !unsupported {
            let base_lossless = crate::mixed_output_plan::pixel_lossless_base(&source, global, per_file, &relative, choices.colors.get(id).and_then(|v| v.as_ref()), avif_depth)?;
            if base_lossless == base { Some((base_lossless, destination.clone())) }
            else {
                let target = crate::mixed_output_plan::choose(&base_lossless, rename_new, &mut outputs)?;
                if target.to_string_lossy().eq_ignore_ascii_case(&source.to_string_lossy()) {
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, "Lossless output cannot replace its source."));
                }
                if target.try_exists()? {
                    let existing = SourceSnapshot::capture(&target, cancel)?.identity;
                    if existing.device == identity.device && existing.inode == identity.inode {
                        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Lossless output cannot replace its source."));
                    }
                }
                if replace { replacements.capture(id, &target, cancel)?; }
                Some((base_lossless, target))
            }
        } else { None };
        let transcode_plan = if !unsupported && is_lossy_jfif && raw_settings["compareJpegTranscode"] == true {
            let alt = crate::mixed_output_plan::jpeg_transcode_base(&source, global, &relative, false)?;
            let target = if alt == base {
                destination.clone()
            } else if let Some((_, target)) = lossless_plan.as_ref().filter(|(pixel, _)| *pixel == alt) {
                target.clone()
            } else {
                let target = crate::mixed_output_plan::choose(&alt, rename_new, &mut outputs)?;
                if target.try_exists()? {
                    let existing = SourceSnapshot::capture(&target, cancel)?.identity;
                    if existing.device == identity.device && existing.inode == identity.inode {
                        return Err(io::Error::new(io::ErrorKind::InvalidInput, "JPEG comparison cannot replace its source."));
                    }
                }
                if replace { replacements.capture(id, &target, cancel)?; }
                target
            };
            Some(target)
        } else { None };
        if replace && !unsupported {
            replacements.capture(id, &destination, cancel)?;
            if !compare && transcode_plan.is_none() && is_jfif && (is_lossy_jfif || raw_settings["preset"] == "lossless") && raw_settings["jpegFallback"] == true && jpeg.as_ref().is_some_and(|v| matches!(v.output_bit_depth, crate::encoder_arguments::OutputBitDepth::Auto)) {
                let fallback = crate::mixed_output_plan::jpeg_fallback_base(&source, global, &relative)?;
                if fallback != destination {
                    crate::mixed_output_plan::choose(&fallback, false, &mut outputs)?;
                    replacements.capture(id, &fallback, cancel)?;
                }
            }
        }
        let directory = source
            .parent()
            .ok_or_else(|| io::Error::other("Source directory missing"))?;
        let name = source
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| io::Error::other("Invalid source name"))?;
        let mut file = json!({"id":id,"path":source,"name":name,"directory":directory,"extension":format!(".{extension}"),"size":identity.size});
        if !unsupported {
            file["plannedOutput"] = json!(destination);
        }
        if let Some(target) = &transcode_plan { file["jpegTranscodeOutput"] = json!(target); }
        if let Some((_, target)) = &lossless_plan { file["losslessOutput"] = json!(target); }
        if let Some(depth) = avif_depth {
            file["avifSourceDepth"] = json!(depth);
        }
        if specific {
            file["relativeDirectory"] = json!(relative.to_str().ok_or_else(|| io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid source layout"
            ))?);
        }
        let color = choices.colors.get(id).and_then(|value| value.clone());
        let per_encoding = choices.encoding.get(id).and_then(|value| value.clone());
        let iff_alpha = choices.iff_alpha.get(id).and_then(|value| value.clone());
        if color.is_some() || per_encoding.is_some() || iff_alpha.is_some() {
            let stored = crate::per_file_settings::StoredChoices {
                version: 1,
                color,
                encoding: per_encoding,
                selection: None,
                reviewed_identity: choices.identities.get(id).and_then(|v| v.clone()),
                iff_alpha,
            };
            let value = serde_json::to_value(&stored).map_err(io::Error::other)?;
            crate::per_file_settings::StoredChoices::parse(&value, id, &extension)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
            file["reviewedChoices"] = value;
        }
        files.push(file);
        states.insert(id.clone(), QueueState::Pending);
        identities.insert(
            id.clone(),
            serde_json::to_value(&identity).map_err(io::Error::other)?,
        );
        jobs.push(if unsupported {
            MixedJob::Unsupported(crate::mixed_batch::UnsupportedJob {
                id: id.clone(),
                source,
                expected_identity: identity,
                journal_dir: journal.to_owned(),
            })
        } else if is_transcode {
            MixedJob::Jpeg(JpegJob {
                id: id.clone(),
                source,
                expected_identity: identity,
                destination,
                journal_dir: journal.to_owned(),
                reconstruction_root: reconstruction_root.to_owned(),
            })
        } else if is_lossy_jfif {
            #[cfg(windows)]
            {
                MixedJob::LossyJfif(RasterJob {
                    id: id.clone(),
                    source,
                    expected_identity: identity,
                    destination,
                    journal_dir: journal.to_owned(),
                    kind: RasterKind::Jfif {
                        reference_decoder: reference_decoder.to_owned(),
                    },
                })
            }
            #[cfg(not(windows))]
            {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Lossy JFIF jobs require Windows",
                ));
            }
        } else if is_jfif {
            MixedJob::Raster(RasterJob {
                id: id.clone(),
                source,
                expected_identity: identity,
                destination,
                journal_dir: journal.to_owned(),
                kind: if is_bmp {
                    RasterKind::Bmp {
                        scratch_root: reconstruction_root.to_owned(),
                    }
                } else {
                    RasterKind::Jfif {
                        reference_decoder: reference_decoder.to_owned(),
                    }
                },
            })
        } else if is_jxr {
            #[cfg(windows)]
            {
                let bin = png_tools
                    .decoder
                    .parent()
                    .ok_or_else(|| io::Error::other("Encoder directory missing"))?;
                MixedJob::Jxr(crate::jxr_batch::JxrJob {
                    id: id.clone(),
                    source,
                    expected_identity: identity,
                    destination,
                    journal_dir: journal.to_owned(),
                    scratch_root: reconstruction_root.to_owned(),
                    helper: bin.join("jxr-preview.exe"),
                })
            }
            #[cfg(not(windows))]
            {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "JPEG XR conversion requires Windows",
                ));
            }
        } else if is_webp {
            #[cfg(windows)]
            {
                let bin = png_tools
                    .decoder
                    .parent()
                    .ok_or_else(|| io::Error::other("Encoder directory missing"))?;
                MixedJob::Webp(crate::webp_batch::WebpJob {
                    id: id.clone(),
                    source,
                    expected_identity: identity,
                    destination,
                    journal_dir: journal.to_owned(),
                    scratch_root: reconstruction_root.to_owned(),
                    helper: bin.join("webp_reference.exe"),
                })
            }
            #[cfg(not(windows))]
            {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "WebP conversion requires Windows",
                ));
            }
        } else if crate::still_format::coder(&extension).is_some() {
            #[cfg(windows)]
            {
                MixedJob::Still(crate::still_batch::StillJob {
                    id: id.clone(),
                    source,
                    expected_identity: identity,
                    destination,
                    journal_dir: journal.to_owned(),
                    scratch_root: reconstruction_root.to_owned(),
                })
            }
            #[cfg(not(windows))]
            return Err(io::Error::new(io::ErrorKind::Unsupported, "Still raster conversion requires Windows"));
        } else if is_tga {
            #[cfg(windows)]
            {
                MixedJob::Tga(crate::tga_batch::TgaJob {
                    id: id.clone(),
                    source,
                    expected_identity: identity,
                    destination,
                    journal_dir: journal.to_owned(),
                    scratch_root: reconstruction_root.to_owned(),
                })
            }
            #[cfg(not(windows))]
            {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "TGA conversion requires Windows",
                ));
            }
        } else if is_bmp {
            #[cfg(windows)]
            {
                MixedJob::BmpPixel(crate::bmp_pixel_batch::BmpPixelJob {
                    id: id.clone(),
                    source,
                    expected_identity: identity,
                    destination,
                    journal_dir: journal.to_owned(),
                    scratch_root: reconstruction_root.to_owned(),
                })
            }
            #[cfg(not(windows))]
            {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "BMP conversion requires Windows",
                ));
            }
        } else if is_gif {
            #[cfg(windows)]
            {
                MixedJob::Gif(crate::gif_batch::GifJob {
                    id: id.clone(),
                    source,
                    expected_identity: identity,
                    destination,
                    journal_dir: journal.to_owned(),
                    scratch_root: reconstruction_root.to_owned(),
                })
            }
            #[cfg(not(windows))]
            {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "GIF conversion requires Windows",
                ));
            }
        } else if is_tiff {
            #[cfg(windows)]
            {
                let bin = png_tools
                    .decoder
                    .parent()
                    .ok_or_else(|| io::Error::other("Encoder directory missing"))?;
                MixedJob::Tiff(crate::tiff_batch::TiffJob {
                    id: id.clone(),
                    source,
                    expected_identity: identity,
                    destination,
                    journal_dir: journal.to_owned(),
                    scratch_root: reconstruction_root.to_owned(),
                    helper: bin.join("tiff_reference.exe"),
                })
            }
            #[cfg(not(windows))]
            {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "TIFF conversion requires Windows",
                ));
            }
        } else if is_heic {
            #[cfg(windows)]
            {
                let bin = png_tools
                    .decoder
                    .parent()
                    .ok_or_else(|| io::Error::other("Encoder directory missing"))?;
                MixedJob::Heic(crate::heic_batch::HeicJob {
                    id: id.clone(),
                    source,
                    expected_identity: identity,
                    destination,
                    journal_dir: journal.to_owned(),
                    scratch_root: reconstruction_root.to_owned(),
                    helper: bin.join("heic_reference.exe"),
                    magick: bin.join("imagemagick/magick.exe"),
                })
            }
            #[cfg(not(windows))]
            {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "HEIC conversion requires Windows",
                ));
            }
        } else if is_iff {
            MixedJob::IffReview(crate::mixed_batch::IffReviewJob {
                id: id.clone(),
                source,
                expected_identity: identity,
                destination,
                journal_dir: journal.to_owned(),
                scratch_root: reconstruction_root.to_owned(),
            })
        } else if is_avif {
            #[cfg(windows)]
            {
                let bin = png_tools
                    .decoder
                    .parent()
                    .ok_or_else(|| io::Error::other("Encoder directory missing"))?;
                let decoder = bin.join("avifdec.exe");
                if !decoder.is_file() {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "AVIF decoder unavailable",
                    ));
                }
                MixedJob::Avif(crate::avif_batch::AvifJob {
                    id: id.clone(),
                    source,
                    expected_identity: identity,
                    destination,
                    journal_dir: journal.to_owned(),
                    scratch_root: reconstruction_root.to_owned(),
                    decoder,
                    planned_source_depth: avif_depth,
                })
            }
            #[cfg(not(windows))]
            {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "AVIF jobs require Windows",
                ));
            }
        } else if is_exr {
            #[cfg(windows)]
            {
                let bin = png_tools
                    .decoder
                    .parent()
                    .ok_or_else(|| io::Error::other("Encoder directory missing"))?;
                let helper = bin.join("exr-alpha.exe");
                let magick = bin.join("imagemagick").join("magick.exe");
                if !helper.is_file() || !magick.is_file() {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "EXR tools unavailable",
                    ));
                }
                MixedJob::Exr(crate::exr_batch::ExrJob {
                    id: id.clone(),
                    source,
                    expected_identity: identity,
                    destination,
                    journal_dir: journal.to_owned(),
                    scratch_root: reconstruction_root.to_owned(),
                    helper,
                    magick,
                })
            }
            #[cfg(not(windows))]
            {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "EXR jobs require Windows",
                ));
            }
        } else {
            MixedJob::Png(PngJob {
                id: id.clone(),
                source,
                expected_identity: identity,
                destination,
                journal_dir: journal.to_owned(),
            })
        });
    }
    if !sources.is_disjoint(&outputs) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Output conflicts with source",
        ));
    }
    if control.is_cancelled() || cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Batch cancelled before acceptance",
        ));
    }
    let replacements = replacements.finish(&mut outputs, raw_settings["existingAction"] == "overwrite")?;
    checkpoint.begin(Checkpoint {
        version: 1,
        settings: serde_json::to_value(global).map_err(io::Error::other)?,
        files,
        states,
        modified: BTreeMap::new(),
        results: BTreeMap::new(),
        identities,
    })?;
    mixed_batch::run_resolved_observed(
        resolve,
        resolve_relative,
        jobs,
        workers,
        control,
        &checkpoint,
        png_tools,
        jpeg_tools,
        cancel,
        timeout,
        reserves,
        encoding,
        allow_private_auto_move,
        replacements,
        observer,
    )
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{collections::HashMap, fs, time::Duration};
    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0, 0, 0, 12,
        73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0,
        0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    #[test]
    fn parallel_preparation_preserves_order_and_reports_the_first_failure() {
        let inputs: Vec<_> = (0..32).collect();
        let control = BatchControl::new();
        let cancel = AtomicBool::new(false);
        let outputs = prepare_in_order(&inputs, &control, &cancel, |&index| {
            if index == 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(index)
        })
        .unwrap();
        assert_eq!(outputs, inputs);
        let error = prepare_in_order(&inputs, &control, &cancel, |&index| {
            if index == 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err::<(), _>(io::Error::other(index.to_string()))
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "0");
        cancel.store(true, Ordering::Release);
        let cancelled = prepare_in_order(&inputs, &control, &cancel, |_| -> io::Result<()> {
            panic!("cancelled reads must not start")
        })
        .unwrap_err();
        assert_eq!(cancelled.kind(), io::ErrorKind::Interrupted);
    }

    fn safe_settings() -> Settings {
        let mut v = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        v["originalAction"] = json!("keep");
        v["protectedOriginalAction"] = json!("keep");
        v["keepOriginalIfNotSmaller"] = json!(false);
        v["outputMode"] = json!("original");
        v["existingAction"] = json!("skip");
        v["appendNames"] = json!(false);
        v["copyOutputCreationTime"] = json!(false);
        v["copyOutputModifiedTime"] = json!(false);
        v["distance"] = json!(0);
        v["effort"] = json!(7);
        v["mathMode"] = json!("modular");
        v["forceVardct"] = json!(false);
        v["encoderThreads"] = json!(1);
        v["encoderTimeoutMinutes"] = json!(1);
        Settings::parse(v).unwrap()
    }
    #[test]
    fn recovered_catalog_identity_is_rechecked_before_batch_acceptance() {
        let root =
            std::env::temp_dir().join(format!("jxl-recovered-binding-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, PNG).unwrap();
        let identity = SourceSnapshot::capture(&source, &AtomicBool::new(false))
            .unwrap()
            .identity;
        let full = serde_json::to_value(&identity).unwrap();
        let catalog = DropState::default();
        let id = uuid::Uuid::new_v4().to_string();
        let mut legacy = full.clone();
        legacy.as_object_mut().unwrap().remove("sha256");
        assert!(catalog
            .register_recovered(&id, &source, Path::new(""), &legacy)
            .is_err());
        let mut unknown = full.clone();
        unknown["extra"] = json!(true);
        assert!(catalog
            .register_recovered(&id, &source, Path::new(""), &unknown)
            .is_err());
        catalog
            .register_recovered(&id, &source, Path::new(""), &full)
            .unwrap();
        assert_eq!(
            catalog.resolve_bound(&id).unwrap(),
            (source.clone(), Some(identity))
        );
        fs::write(&source, b"replacement bytes").unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let tools = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let jpeg_tools = JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        };
        let checkpoint = root.join("queue.json");
        let result = run_observed(
            &catalog,
            &[id],
            &safe_settings(),
            &crate::per_file_settings::Choices::default(),
            checkpoint.clone(),
            &root.join("journal"),
            &root,
            &bin.join("imagemagick/magick.exe"),
            &tools,
            &jpeg_tools,
            &BatchControl::new(),
            &AtomicBool::new(false),
            |_| {},
        );
        assert!(result.is_err());
        assert!(!checkpoint.exists());
        assert_eq!(fs::read(&source).unwrap(), b"replacement bytes");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn recovered_policy_survives_readd_and_hardlink_alias_in_mixed_queues() {
        let root =
            std::env::temp_dir().join(format!("jxl-recovery-policy-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("recovered.png");
        let alias = root.join("alias.png");
        let normal = root.join("normal.png");
        fs::write(&source, PNG).unwrap();
        fs::write(&normal, PNG).unwrap();
        fs::hard_link(&source, &alias).unwrap();
        let cancel = AtomicBool::new(false);
        let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let catalog = DropState::default();
        let id = uuid::Uuid::new_v4().to_string();
        catalog
            .register_recovered(
                &id,
                &source,
                Path::new(""),
                &serde_json::to_value(identity).unwrap(),
            )
            .unwrap();
        let readded = crate::drop_intake::build_result(
            crate::catalog::discover(&[source.clone()], &[]),
            &catalog,
        )
        .unwrap();
        assert_eq!(serde_json::to_value(readded).unwrap()["files"][0]["id"], id);
        let aliases = crate::drop_intake::build_result(
            crate::catalog::discover(&[alias.clone(), normal.clone()], &[]),
            &catalog,
        )
        .unwrap();
        let aliases = serde_json::to_value(aliases).unwrap();
        let entries = aliases["files"].as_array().unwrap();
        let find_id = |path: &Path| {
            entries
                .iter()
                .find(|f| f["path"].as_str() == path.to_str())
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let alias_id = find_id(&alias);
        let normal_id = find_id(&normal);
        let history = catalog.recovered_history().unwrap();
        let mut safe = serde_json::to_value(safe_settings()).unwrap();
        safe["existingAction"] = json!("rename-new");
        safe["protectOriginals"] = json!(true);
        let safe_settings = Settings::parse(safe.clone()).unwrap();
        assert!(enforce_recovery_policy_before_planning(
            &catalog,
            &[normal_id.clone(), alias_id.clone()],
            &safe_settings,
            &history
        )
        .is_ok());
        for (key, value) in [
            ("existingAction", json!("skip")),
            ("originalAction", json!("move")),
            ("protectOriginals", json!(false)),
            ("protectedOriginalAction", json!("archive")),
        ] {
            let mut changed = safe.clone();
            changed[key] = value;
            let unsafe_settings = Settings::parse(changed).unwrap();
            for recovered in [&id, &alias_id] {
                let err = enforce_recovery_policy_before_planning(
                    &catalog,
                    &[normal_id.clone(), recovered.clone()],
                    &unsafe_settings,
                    &history,
                )
                .unwrap_err();
                assert_eq!(
                    err.to_string(),
                    crate::batch_adapter::RECOVERED_POLICY_ERROR
                );
            }
            assert!(enforce_recovery_policy_before_planning(
                &catalog,
                &[normal_id.clone()],
                &unsafe_settings,
                &history
            )
            .is_ok());
        }
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (encoder, decoder, inspector, magick) = (
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
            bin.join("imagemagick/magick.exe"),
        );
        let tools = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let jpeg = JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        };
        let checkpoint = root.join("blocked.json");
        let mut unsafe_value = safe.clone();
        unsafe_value["existingAction"] = json!("skip");
        let unsafe_settings = Settings::parse(unsafe_value).unwrap();
        let blocked = run_observed(
            &catalog,
            &[normal_id, alias_id],
            &unsafe_settings,
            &crate::per_file_settings::Choices::default(),
            checkpoint.clone(),
            &root.join("journal"),
            &root,
            &magick,
            &tools,
            &jpeg,
            &BatchControl::new(),
            &cancel,
            |_| {},
        );
        assert_eq!(
            blocked.err().unwrap().to_string(),
            crate::batch_adapter::RECOVERED_POLICY_ERROR
        );
        assert!(!checkpoint.exists());
        assert_eq!(fs::read(&source).unwrap(), PNG);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_default_settings_convert_png_and_jpeg_with_auto_threads() {
        let root = std::env::temp_dir().join(format!("jxl-default-mixed-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let magick = bin.join("imagemagick/magick.exe");
        let png = root.join("a.png");
        let jpeg = root.join("b.jpg");
        let bmp = root.join("unsupported.bmp");
        fs::write(&png, PNG).unwrap();
        fs::write(&bmp, b"placeholder").unwrap();
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "32x20".into(),
                "gradient:red-blue".into(),
                jpeg.as_os_str().into(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let original_png = fs::read(&png).unwrap();
        let original_jpeg = fs::read(&jpeg).unwrap();
        let ids = [
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
        ];
        let paths = HashMap::from([
            (ids[0].clone(), png.clone()),
            (ids[1].clone(), jpeg.clone()),
            (ids[2].clone(), bmp.clone()),
        ]);
        let settings = Settings::defaults(encoder.to_str().unwrap(), 16);
        let checkpoint = root.join("queue.json");
        let tools = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let jpeg_tools = JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        };
        let result = run_resolved_observed_with_layout(
            |id| {
                paths
                    .get(id)
                    .cloned()
                    .ok_or_else(|| io::Error::other("unknown"))
            },
            None,
            None,
            None,
            None,
            &ids,
            &settings,
            &crate::per_file_settings::Choices::default(),
            checkpoint.clone(),
            &root.join("journal"),
            &root,
            &magick,
            &tools,
            &jpeg_tools,
            &BatchControl::new(),
            &AtomicBool::new(false),
            false,
            |_| {},
        )
        .unwrap();
        assert!(!result.results.items.is_empty());
        let saved = QueueCheckpoint::new(checkpoint.clone())
            .read()
            .unwrap()
            .unwrap();
        assert_eq!(saved.settings["encoderThreads"], "auto");
        assert_eq!(saved.settings["jpegFallback"], true);
        assert_eq!(saved.settings["originalAction"], "keep");
        assert_eq!(saved.settings["protectedOriginalAction"], "keep");
        for (id, source) in ids[..2].iter().zip([&png, &jpeg]) {
            assert_eq!(
                saved.results[id]["status"], "success",
                "{:?}",
                saved.results[id]
            );
            let output = PathBuf::from(saved.results[id]["outputPath"].as_str().unwrap());
            assert!(output.is_file());
            assert_eq!(
                output.parent().unwrap().file_name().unwrap(),
                "_JXLBC_Output"
            );
            assert_eq!(
                fs::metadata(output).unwrap().modified().unwrap(),
                fs::metadata(source).unwrap().modified().unwrap()
            );
        }
        assert_eq!(saved.results[&ids[2]]["status"], "error");
        let observations: HashMap<_, _> = ids
            .iter()
            .zip([&png, &jpeg, &bmp])
            .map(|(id, path)| {
                let identity = SourceSnapshot::capture(path, &AtomicBool::new(false))
                    .unwrap()
                    .identity;
                assert_eq!(
                    saved.identities[id],
                    serde_json::to_value(&identity).unwrap()
                );
                (
                    id.clone(),
                    crate::queue_recovery::Observation {
                        path: path.to_str().unwrap().to_owned(),
                        identity,
                    },
                )
            })
            .collect();
        let assessment =
            crate::queue_recovery::assess(&fs::read(&checkpoint).unwrap(), &observations).unwrap();
        assert!(assessment
            .entries
            .iter()
            .all(|e| e.disposition == crate::queue_recovery::Disposition::CompletedForReview));
        let mut altered = observations;
        altered.get_mut(&ids[0]).unwrap().identity.sha256 = "0".repeat(64);
        let mut pending = saved.clone();
        pending.states.insert(ids[0].clone(), QueueState::Pending);
        pending.results.remove(&ids[0]);
        let assessment =
            crate::queue_recovery::assess(&serde_json::to_vec(&pending).unwrap(), &altered)
                .unwrap();
        assert_eq!(
            assessment
                .entries
                .iter()
                .find(|e| e.id == ids[0])
                .unwrap()
                .disposition,
            crate::queue_recovery::Disposition::IdentityUnverified
        );
        // The private conversion service does not itself run the separate
        // post-drain original action supervisor.
        assert_eq!(fs::read(&png).unwrap(), original_png);
        assert_eq!(fs::read(&jpeg).unwrap(), original_jpeg);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn existing_jpeg_output_is_skipped_without_touching_either_file() {
        let root = std::env::temp_dir().join(format!("jxl-skip-jpeg-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let magick = bin.join("imagemagick/magick.exe");
        let source = root.join("source.jpg");
        crate::process_runner::run_tool(&magick, &["-size".into(), "8x8".into(), "gradient:red-blue".into(), source.as_os_str().into()], &AtomicBool::new(false), Duration::from_secs(30)).unwrap();
        let original = fs::read(&source).unwrap();
        let output = root.join("source.jxl");
        fs::write(&output, b"existing output").unwrap();
        let mut settings = serde_json::to_value(safe_settings()).unwrap();
        settings["existingAction"] = json!("skip");
        settings["appendNames"] = json!(false);
        let id = uuid::Uuid::new_v4().to_string();
        let checkpoint = root.join("queue.json");
        let tools = Tools { encoder: &encoder, decoder: &decoder, inspector: &inspector };
        let jpeg = JpegTools { encoder: &encoder, decoder: &decoder };
        run_resolved(|_| Ok(source.clone()), &[id.clone()], &Settings::parse(settings).unwrap(), checkpoint.clone(), &root.join("journal"), &root, &magick, &tools, &jpeg, &BatchControl::new(), &AtomicBool::new(false), |_| {}).unwrap();
        let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
        assert_eq!(saved.results[&id]["status"], "skipped");
        assert_eq!(fs::read(&source).unwrap(), original);
        assert_eq!(fs::read(&output).unwrap(), b"existing output");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn collision_policies_publish_verified_png_and_preserve_original() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let tools = Tools { encoder: &encoder, decoder: &decoder, inspector: &inspector };
        let jpeg = JpegTools { encoder: &encoder, decoder: &decoder };
        for action in ["overwrite", "rename-old"] {
            let root = std::env::temp_dir().join(format!("jxl-replace-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let source = root.join("source.png");
            let output = root.join("source.jxl");
            fs::write(&source, PNG).unwrap();
            fs::write(&output, b"previous").unwrap();
            let mut value = serde_json::to_value(safe_settings()).unwrap();
            value["existingAction"] = json!(action);
            let report = run_resolved(
                |_| Ok(source.clone()),
                &[uuid::Uuid::new_v4().to_string()],
                &Settings::parse(value).unwrap(),
                root.join("queue.json"),
                &root.join("journal"),
                &root,
                &bin.join("imagemagick/magick.exe"),
                &tools,
                &jpeg,
                &BatchControl::new(),
                &AtomicBool::new(false),
                |_| {},
            ).unwrap();
            assert!(matches!(report.results.items[0], Some(crate::batch_scheduler::JobResult::Success(
                crate::checkpointed_batch::Completed::Success(_)
            ))), "{action}");
            let intent = fs::read_dir(root.join("journal")).unwrap()
                .filter_map(|entry| crate::output_commit::review_intent(&entry.ok()?.path()).ok())
                .next().unwrap();
            assert!(intent.completion_marker_present);
            assert_eq!(intent.intent.previous_output_backup, Some(root.join("source.old.jxl")));
            assert_ne!(fs::read(output).unwrap(), b"previous");
            assert_eq!(fs::read_to_string(root.join("source.old.jxl")).ok().as_deref(),
                (action == "rename-old").then_some("previous"));
            assert_eq!(fs::read(&source).unwrap(), PNG);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn mixed_png_preserves_selected_times_before_publication() {
        use std::time::SystemTime;
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let root = std::env::temp_dir().join(format!("jxl-mixed-dates-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, PNG).unwrap();
        let file = fs::OpenOptions::new().write(true).open(&source).unwrap();
        file.set_times(
            fs::FileTimes::new()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000)),
        )
        .unwrap();
        drop(file);
        let mut value = serde_json::to_value(safe_settings()).unwrap();
        value["copyOutputCreationTime"] = json!(true);
        value["copyOutputModifiedTime"] = json!(true);
        let settings = Settings::parse(value).unwrap();
        let png_tools = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let jpeg_tools = JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        };
        let report = run_resolved(
            |_| Ok(source.clone()),
            &[uuid::Uuid::new_v4().to_string()],
            &settings,
            root.join("queue.json"),
            &root.join("journal"),
            &root,
            &bin.join("imagemagick/magick.exe"),
            &png_tools,
            &jpeg_tools,
            &BatchControl::new(),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(matches!(
            report.results.items[0],
            Some(crate::batch_scheduler::JobResult::Success(
                crate::checkpointed_batch::Completed::Success(_)
            ))
        ));
        let output = root.join("source.jxl");
        assert_eq!(
            fs::metadata(&source).unwrap().modified().unwrap(),
            fs::metadata(&output).unwrap().modified().unwrap()
        );
        assert_eq!(
            fs::metadata(&source).unwrap().created().unwrap(),
            fs::metadata(&output).unwrap().created().unwrap()
        );
        assert_eq!(fs::read(&source).unwrap(), PNG);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[cfg(windows)]
    fn mixed_png_exr_iff_produces_ordered_durable_review_results() {
        use crate::batch_scheduler::{BatchEvent, JobResult};
        use crate::checkpointed_batch::{BatchError, CheckpointNotice};
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let magick = bin.join("imagemagick/magick.exe");
        if [
            &encoder,
            &decoder,
            &inspector,
            &magick,
            &bin.join("exr-alpha.exe"),
        ]
        .iter()
        .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-review-mixed-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let files = [
            ("a.png", PNG),
            ("b.exr", b"dummy exr".as_slice()),
            ("c.iff", b"dummy iff".as_slice()),
        ];
        let mut paths = HashMap::new();
        let mut ids = Vec::new();
        for (name, bytes) in files {
            let id = uuid::Uuid::new_v4().to_string();
            let path = root.join(name);
            fs::write(&path, bytes).unwrap();
            paths.insert(id.clone(), path);
            ids.push(id);
        }
        let mut value = serde_json::to_value(safe_settings()).unwrap();
        value["iffColor"] = json!("unknown");
        value["exrAssumeSrgb"] = json!(false);
        let settings = Settings::parse(value).unwrap();
        let pt = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let jt = JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        };
        let checkpoint = root.join("checkpoint.json");
        let mut terminals = vec![false; 3];
        let mut reviews = HashMap::new();
        let report = run_resolved_observed(
            |id| {
                paths
                    .get(id)
                    .cloned()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "unauthorized"))
            },
            &ids,
            &settings,
            &crate::per_file_settings::Choices::default(),
            checkpoint.clone(),
            &root.join("journal"),
            &root,
            &magick,
            &pt,
            &jt,
            &BatchControl::new(),
            &AtomicBool::new(false),
            |notice| match notice {
                CheckpointNotice::Result { index, result } => {
                    assert!(!terminals[index]);
                    terminals[index] = true;
                    if let JobResult::Failure(BatchError::Review { record, .. }) = result {
                        reviews.insert(index, record.clone());
                    }
                }
                CheckpointNotice::Progress(BatchEvent::JobFinished { index, .. }) => {
                    assert!(terminals[index])
                }
                _ => {}
            },
        )
        .unwrap();
        assert!(!report.results.cancelled);
        assert!(terminals.iter().all(|v| *v));
        assert_eq!(reviews[&1]["reviewIssue"], "exr-missing-color");
        assert_eq!(reviews[&2]["reviewIssue"], "iff-unknown-color");
        assert!(reviews
            .values()
            .all(|r| r["message"].as_str().is_some_and(|s| !s.is_empty())));
        let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
        assert_eq!(saved.states[&ids[0]], QueueState::Succeeded);
        for index in [1, 2] {
            assert_eq!(saved.states[&ids[index]], QueueState::Failed);
            assert_eq!(
                saved.results[&ids[index]]["reviewIssue"],
                reviews[&index]["reviewIssue"]
            );
        }
        for (name, bytes) in files {
            assert_eq!(fs::read(root.join(name)).unwrap(), bytes);
        }
        let mut stale_choices = crate::per_file_settings::Choices::default();
        stale_choices.colors.insert(
            ids[1].clone(),
            Some(crate::per_file_settings::Color::LinearSrgb),
        );
        let mut stale = crate::source_identity::SourceSnapshot::capture(
            &paths[&ids[1]],
            &AtomicBool::new(false),
        )
        .unwrap()
        .identity;
        stale.sha256 = if stale.sha256 == "a".repeat(64) {
            "b".repeat(64)
        } else {
            "a".repeat(64)
        };
        stale_choices.identities.insert(ids[1].clone(), Some(stale));
        let stale_checkpoint = root.join("stale-checkpoint.json");
        let report = run_resolved_observed(
            |id| {
                paths
                    .get(id)
                    .cloned()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "unauthorized"))
            },
            &ids,
            &settings,
            &stale_choices,
            stale_checkpoint.clone(),
            &root.join("journal"),
            &root,
            &magick,
            &pt,
            &jt,
            &BatchControl::new(),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(!report.results.cancelled);
        let stale_saved = QueueCheckpoint::new(stale_checkpoint)
            .read()
            .unwrap()
            .unwrap();
        assert_eq!(
            stale_saved.results[&ids[1]]["reviewIssue"],
            "source-changed"
        );
        assert_eq!(
            stale_saved.results[&ids[2]]["reviewIssue"],
            "iff-unknown-color"
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[cfg(windows)]
    fn mixed_encoding_overrides_are_independent_and_durable() {
        use crate::per_file_settings::{Choices, EncodingOverride};
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let magick = bin.join("imagemagick/magick.exe");
        if [&encoder, &decoder, &inspector, &magick]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-override-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let a = root.join("a.png");
        let b = root.join("b.png");
        let c = root.join("c.jpg");
        let cancel = AtomicBool::new(false);
        {
            let mut encoder = png::Encoder::new(fs::File::create(&a).unwrap(), 64, 64);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            let mut writer = encoder.write_header().unwrap();
            let pixels: Vec<u8> = (0..64 * 64)
                .flat_map(|i| {
                    [
                        ((i * 3) % 256) as u8,
                        ((i * 7) % 256) as u8,
                        ((i * 11) % 256) as u8,
                    ]
                })
                .collect();
            writer.write_image_data(&pixels).unwrap();
        }
        fs::copy(&a, &b).unwrap();
        crate::process_runner::run_tool(
            &magick,
            &[a.as_os_str().into(), c.as_os_str().into()],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let originals: Vec<_> = [&a, &b, &c].iter().map(|p| fs::read(p).unwrap()).collect();
        let ids: Vec<_> = (0..3).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        let paths: HashMap<_, _> = ids
            .iter()
            .cloned()
            .zip([a.clone(), b.clone(), c.clone()])
            .collect();
        let mut choices = Choices::default();
        for (i, path) in [&a, &b, &c].iter().enumerate() {
            choices.identities.insert(
                ids[i].clone(),
                Some(
                    crate::source_identity::SourceSnapshot::capture(path, &cancel)
                        .unwrap()
                        .identity,
                ),
            );
            choices.encoding.insert(
                ids[i].clone(),
                Some(EncodingOverride {
                    distance: Some(if i == 1 { 2.0 } else { 0.0 }),
                    effort: Some(if i == 0 { 3 } else { 5 }),
                    output_bit_depth: if i == 0 { Some(json!(8)) } else { None },
                }),
            );
        }
        let pt = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let jt = JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        };
        let checkpoint = root.join("checkpoint.json");
        let report = run_resolved_observed(
            |id| {
                paths
                    .get(id)
                    .cloned()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "unauthorized"))
            },
            &ids,
            &safe_settings(),
            &choices,
            checkpoint.clone(),
            &root.join("journal"),
            &root,
            &magick,
            &pt,
            &jt,
            &BatchControl::new(),
            &cancel,
            |_| {},
        )
        .unwrap();
        assert!(!report.results.cancelled);
        let saved = QueueCheckpoint::new(checkpoint.clone())
            .read()
            .unwrap()
            .unwrap();
        assert_eq!(
            saved.states[&ids[0]],
            QueueState::Succeeded,
            "{:?}",
            saved.results
        );
        assert_eq!(
            saved.states[&ids[1]],
            QueueState::Succeeded,
            "{:?}",
            saved.results
        );
        assert_eq!(saved.results[&ids[2]]["status"], "error");
        assert_eq!(saved.results[&ids[0]]["distance"], 0.0);
        assert_eq!(saved.results[&ids[0]]["effort"], 3);
        assert_eq!(saved.results[&ids[0]]["outputBitDepth"], 8);
        assert_eq!(saved.results[&ids[1]]["distance"], 2.0);
        assert_eq!(saved.results[&ids[1]]["effort"], 5);
        assert_ne!(
            fs::read(a.with_extension("jxl")).unwrap(),
            fs::read(b.with_extension("jxl")).unwrap()
        );
        assert!(!c.with_extension("jxl").exists());
        for (i, path) in [&a, &b, &c].iter().enumerate() {
            assert_eq!(fs::read(path).unwrap(), originals[i]);
        }
        assert_eq!(
            saved.files[1]["reviewedChoices"]["encoding"]["distance"],
            2.0
        );
        let observations = ids
            .iter()
            .map(|id| {
                (
                    id.clone(),
                    crate::queue_recovery::Observation {
                        path: paths[id].to_string_lossy().into_owned(),
                        identity: choices.identities[id].clone().unwrap(),
                    },
                )
            })
            .collect();
        let assessment =
            crate::queue_recovery::assess(&fs::read(&checkpoint).unwrap(), &observations).unwrap();
        assert_eq!(
            assessment.entries[1]
                .reviewed_choices
                .as_ref()
                .unwrap()
                .encoding
                .as_ref()
                .unwrap()
                .distance,
            Some(2.0)
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[cfg(windows)]
    fn mixed_named_subfolder_outputs_avoid_existing_files_and_record_paths() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let magick = bin.join("imagemagick/magick.exe");
        if [&encoder, &decoder, &inspector, &magick]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-named-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let png = root.join("a.png");
        let jpeg = root.join("b.jpg");
        fs::write(&png, PNG).unwrap();
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "4x4".into(),
                "xc:red".into(),
                jpeg.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let original = fs::read(&jpeg).unwrap();
        let mut value = serde_json::to_value(safe_settings()).unwrap();
        value["outputMode"] = json!("subfolder");
        value["subfolder"] = json!("_JXLBC_Test");
        value["existingAction"] = json!("rename-new");
        value["appendNames"] = json!(true);
        value["outputPrefix"] = json!("pre_");
        value["outputSuffix"] = json!("_done");
        let settings = Settings::parse(value).unwrap();
        let base = crate::mixed_output_plan::base(&png, &settings, None).unwrap();
        fs::create_dir(base.parent().unwrap()).unwrap();
        fs::write(&base, b"existing sentinel").unwrap();
        let png_race = crate::mixed_output_plan::next_available(&base, &base).unwrap();
        let jpeg_race = crate::mixed_output_plan::base(&jpeg, &settings, None).unwrap();
        let a = uuid::Uuid::new_v4().to_string();
        let b = uuid::Uuid::new_v4().to_string();
        let ids = vec![a.clone(), b.clone()];
        let paths: HashMap<_, _> = [(a.clone(), png.clone()), (b.clone(), jpeg.clone())].into();
        let pt = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let jt = JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        };
        let checkpoint = root.join("checkpoint.json");
        let report = run_resolved(
            |id| {
                paths
                    .get(id)
                    .cloned()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "unauthorized"))
            },
            &ids,
            &settings,
            checkpoint.clone(),
            &root.join("journal"),
            &root,
            &magick,
            &pt,
            &jt,
            &BatchControl::new(),
            &cancel,
            |event| {
                if matches!(event, BatchEvent::Started { .. }) {
                    fs::write(&png_race, b"png race").unwrap();
                    fs::write(&jpeg_race, b"jpeg race").unwrap();
                }
            },
        )
        .unwrap();
        assert!(!report.results.cancelled);
        let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
        assert_eq!(
            saved.states[&a],
            QueueState::Succeeded,
            "{:?}",
            saved.results
        );
        assert_eq!(
            saved.states[&b],
            QueueState::Succeeded,
            "{:?}",
            saved.results
        );
        let png_output = PathBuf::from(saved.results[&a]["outputPath"].as_str().unwrap());
        let jpeg_output = PathBuf::from(saved.results[&b]["outputPath"].as_str().unwrap());
        assert_eq!(fs::read(&base).unwrap(), b"existing sentinel");
        assert_eq!(fs::read(&png_race).unwrap(), b"png race");
        assert_eq!(fs::read(&jpeg_race).unwrap(), b"jpeg race");
        assert!(png_output
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("(2).jxl"));
        assert!(jpeg_output
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("JPEG transcode e7"));
        assert_eq!(
            saved.files[0]["plannedOutput"],
            png_output.to_string_lossy().as_ref()
        );
        assert_eq!(
            saved.files[1]["plannedOutput"],
            jpeg_output.to_string_lossy().as_ref()
        );
        assert_eq!(fs::read(&png).unwrap(), PNG);
        assert_eq!(fs::read(&jpeg).unwrap(), original);
        let fresh = root.join("fresh.png");
        fs::write(&fresh, PNG).unwrap();
        let fresh_id = uuid::Uuid::new_v4().to_string();
        let mut fresh_settings = serde_json::to_value(&settings).unwrap();
        fresh_settings["subfolder"] = json!("_JXLBC_New");
        let fresh_settings = Settings::parse(fresh_settings).unwrap();
        let fresh_checkpoint = root.join("fresh-checkpoint.json");
        let fresh_report = run_resolved(
            |id| {
                if id == fresh_id {
                    Ok(fresh.clone())
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "unauthorized",
                    ))
                }
            },
            std::slice::from_ref(&fresh_id),
            &fresh_settings,
            fresh_checkpoint.clone(),
            &root.join("journal"),
            &root,
            &magick,
            &pt,
            &jt,
            &BatchControl::new(),
            &cancel,
            |_| {},
        )
        .unwrap();
        assert!(!fresh_report.results.cancelled);
        let fresh_saved = QueueCheckpoint::new(fresh_checkpoint)
            .read()
            .unwrap()
            .unwrap();
        assert_eq!(fresh_saved.states[&fresh_id], QueueState::Succeeded);
        assert!(root.join("_JXLBC_New").is_dir());
        assert_eq!(fs::read(fresh).unwrap(), PNG);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[cfg(windows)]
    fn specific_directory_requires_grant_preserves_layout_and_retries_race() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let magick = bin.join("imagemagick/magick.exe");
        if [&encoder, &decoder, &inspector, &magick]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-specific-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let sources = root.join("sources");
        let output = root.join("output");
        fs::create_dir(&sources).unwrap();
        fs::create_dir(&output).unwrap();
        let png = sources.join("a.png");
        let jpeg = sources.join("b.jpg");
        fs::write(&png, PNG).unwrap();
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "4x4".into(),
                "xc:red".into(),
                jpeg.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let jpeg_original = fs::read(&jpeg).unwrap();
        let ids: Vec<_> = (0..2).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        let paths: HashMap<_, _> = [
            (ids[0].clone(), png.clone()),
            (ids[1].clone(), jpeg.clone()),
        ]
        .into();
        let rel = |_: &str| Ok(PathBuf::from("nested/child"));
        let resolve = |id: &str| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "unauthorized"))
        };
        let mut raw = serde_json::to_value(safe_settings()).unwrap();
        raw["outputMode"] = json!("specific");
        raw["outputDir"] = json!(output);
        raw["existingAction"] = json!("rename-new");
        let settings = Settings::parse(raw).unwrap();
        let grants = crate::output_directory_grants::OutputDirectoryGrants::default();
        let checkpoint = root.join("checkpoint.json");
        let pt = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let jt = JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        };
        let run = |grants: &crate::output_directory_grants::OutputDirectoryGrants,
                   observer: &mut dyn for<'a> FnMut(
            crate::checkpointed_batch::CheckpointNotice<
                'a,
                crate::mixed_batch::MixedReceipt,
                io::Error,
            >,
        )| {
            run_resolved_observed_with_layout(
                resolve,
                Some(&rel),
                Some(grants),
                None,
                None,
                &ids,
                &settings,
                &crate::per_file_settings::Choices::default(),
                checkpoint.clone(),
                &root.join("journal"),
                &root,
                &magick,
                &pt,
                &jt,
                &BatchControl::new(),
                &cancel,
                false,
                observer,
            )
        };
        assert!(run(&grants, &mut |_| {}).is_err());
        assert!(!checkpoint.exists());
        grants.grant_picked(output.clone()).unwrap();
        let race = output.join("nested/child/a.jxl");
        let report = run(&grants, &mut |notice| {
            if matches!(
                notice,
                crate::checkpointed_batch::CheckpointNotice::Progress(BatchEvent::Started { .. })
            ) {
                fs::write(&race, b"race sentinel").unwrap();
                assert!(fs::rename(&output, root.join("renamed")).is_err());
            }
        })
        .unwrap();
        assert!(!report.results.cancelled);
        let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
        for id in &ids {
            assert_eq!(
                saved.states[id],
                QueueState::Succeeded,
                "{:?}",
                saved.results
            );
            assert!(
                PathBuf::from(saved.results[id]["outputPath"].as_str().unwrap())
                    .starts_with(output.join("nested/child"))
            );
        }
        assert_eq!(fs::read(&race).unwrap(), b"race sentinel");
        assert_eq!(fs::read(&png).unwrap(), PNG);
        assert_eq!(fs::read(&jpeg).unwrap(), jpeg_original);
        // Layout is checked again after the durable checkpoint; an altered
        // catalog mapping cannot redirect an already planned job.
        let id = uuid::Uuid::new_v4().to_string();
        let mismatch = sources.join("mismatch.png");
        fs::write(&mismatch, PNG).unwrap();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let changed_relative = |_: &str| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                Ok(PathBuf::from("nested"))
            } else {
                Ok(PathBuf::from("other"))
            }
        };
        let mismatch_checkpoint = root.join("mismatch-checkpoint.json");
        let result = run_resolved_observed_with_layout(
            |_| Ok(mismatch.clone()),
            Some(&changed_relative),
            Some(&grants),
            None,
            None,
            std::slice::from_ref(&id),
            &settings,
            &crate::per_file_settings::Choices::default(),
            mismatch_checkpoint.clone(),
            &root.join("journal"),
            &root,
            &magick,
            &pt,
            &jt,
            &BatchControl::new(),
            &cancel,
            false,
            |_| {},
        );
        assert!(result.is_err());
        assert!(!output.join("nested/mismatch.jxl").exists());
        assert_eq!(
            QueueCheckpoint::new(mismatch_checkpoint)
                .read()
                .unwrap()
                .unwrap()
                .states[&id],
            QueueState::Pending
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[cfg(windows)]
    fn mixed_avif_converts_verified_rgb_and_isolates_unsupported_alpha() {
        use crate::batch_scheduler::JobResult;
        use crate::checkpointed_batch::Completed;
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let magick = bin.join("imagemagick/magick.exe");
        let avifenc = bin.join("avifenc.exe");
        let avifdec = bin.join("avifdec.exe");
        if [&encoder, &decoder, &inspector, &magick, &avifenc, &avifdec]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-avif-mixed-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let png = root.join("source.png");
        fs::write(&png, PNG).unwrap();
        let alpha_png = root.join("alpha.png");
        {
            let mut enc = png::Encoder::new(fs::File::create(&alpha_png).unwrap(), 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .unwrap()
                .write_image_data(&[
                    255, 0, 0, 127, 0, 255, 0, 64, 0, 0, 255, 0, 255, 255, 255, 255,
                ])
                .unwrap();
        }
        let rgb = root.join("rgb.avif");
        let alpha = root.join("alpha.avif");
        let cancel = AtomicBool::new(false);
        for (input, output) in [(&png, &rgb), (&alpha_png, &alpha)] {
            crate::process_runner::run_tool(
                &avifenc,
                &[
                    "--cicp".into(),
                    "1/13/1".into(),
                    input.as_os_str().into(),
                    output.as_os_str().into(),
                ],
                &cancel,
                Duration::from_secs(30),
            )
            .unwrap();
        }
        let before_rgb = fs::read(&rgb).unwrap();
        let before_alpha = fs::read(&alpha).unwrap();
        let ids: Vec<_> = (0..3).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        let mut paths: HashMap<_, _> = ids
            .iter()
            .cloned()
            .zip([png.clone(), rgb.clone(), alpha.clone()])
            .collect();
        let mut value = serde_json::to_value(safe_settings()).unwrap();
        value["effort"] = json!(4);
        let settings = Settings::parse(value).unwrap();
        let pt = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let jt = JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        };
        let checkpoint = root.join("checkpoint.json");
        let mut terminal = vec![false; 3];
        let report = run_resolved_observed(
            |id| {
                paths
                    .get(id)
                    .cloned()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "unauthorized"))
            },
            &ids,
            &settings,
            &crate::per_file_settings::Choices::default(),
            checkpoint.clone(),
            &root.join("journal"),
            &root,
            &magick,
            &pt,
            &jt,
            &BatchControl::new(),
            &cancel,
            |notice| match notice {
                crate::checkpointed_batch::CheckpointNotice::Result { index, .. } => {
                    assert!(!terminal[index]);
                    terminal[index] = true;
                }
                crate::checkpointed_batch::CheckpointNotice::Progress(
                    BatchEvent::JobFinished { index, .. },
                ) => assert!(terminal[index]),
                _ => {}
            },
        )
        .unwrap();
        assert!(matches!(
            report.results.items[0],
            Some(JobResult::Success(Completed::Success(_)))
        ));
        assert!(
            matches!(report.results.items[1], Some(JobResult::Success(_))),
            "AVIF RGB not verified"
        );
        assert!(matches!(
            report.results.items[2],
            Some(JobResult::Failure(_))
        ));
        let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
        assert_eq!(saved.states[&ids[0]], QueueState::Succeeded);
        assert_eq!(saved.states[&ids[1]], QueueState::Succeeded);
        assert_eq!(saved.results[&ids[1]]["outputBitDepth"], 16);
        assert_eq!(saved.results[&ids[2]]["status"], "error");
        assert!(!alpha.with_extension("jxl").exists());
        assert_eq!(fs::read(&png).unwrap(), PNG);
        assert_eq!(fs::read(&rgb).unwrap(), before_rgb);
        assert_eq!(fs::read(&alpha).unwrap(), before_alpha);
        let high_depth = root.join("high-depth.avif");
        crate::process_runner::run_tool(
            &avifenc,
            &[
                "--depth".into(),
                "10".into(),
                "--cicp".into(),
                "1/13/1".into(),
                png.as_os_str().into(),
                high_depth.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let before_high_depth = fs::read(&high_depth).unwrap();
        let high_id = uuid::Uuid::new_v4().to_string();
        paths.insert(high_id.clone(), high_depth.clone());
        let mut custom_ids = ids.clone();
        custom_ids.push(high_id.clone());
        let mut custom = serde_json::to_value(Settings::defaults("", 16)).unwrap();
        // The private no-action service deliberately retains originals; all
        // encoding, thread, naming and timestamp settings remain defaults.
        custom["originalAction"] = json!("keep");
        custom["protectedOriginalAction"] = json!("keep");
        let custom = Settings::parse(custom).unwrap();
        let occupied = crate::mixed_output_plan::base_with_review(
            &rgb,
            &custom,
            None,
            None,
            None,
            Path::new(""),
        )
        .unwrap();
        fs::create_dir_all(occupied.parent().unwrap()).unwrap();
        fs::write(&occupied, b"pre-existing output").unwrap();
        let high_occupied = crate::mixed_output_plan::base_with_review_and_avif_depth(
            &high_depth,
            &custom,
            None,
            None,
            None,
            Path::new(""),
            Some(10),
        )
        .unwrap();
        fs::write(&high_occupied, b"existing high-bit output").unwrap();
        let custom_checkpoint = root.join("custom-checkpoint.json");
        let custom_report = run_resolved_observed(
            |id| {
                paths
                    .get(id)
                    .cloned()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "unauthorized"))
            },
            &custom_ids,
            &custom,
            &crate::per_file_settings::Choices::default(),
            custom_checkpoint.clone(),
            &root.join("journal"),
            &root,
            &magick,
            &pt,
            &jt,
            &BatchControl::new(),
            &cancel,
            |_| {},
        )
        .unwrap();
        assert!(!custom_report.results.cancelled);
        let custom_saved = QueueCheckpoint::new(custom_checkpoint)
            .read()
            .unwrap()
            .unwrap();
        assert_eq!(custom_saved.states[&ids[0]], QueueState::Succeeded);
        assert_eq!(custom_saved.states[&ids[1]], QueueState::Succeeded);
        let custom_output = PathBuf::from(
            custom_saved.results[&ids[1]]["outputPath"]
                .as_str()
                .unwrap(),
        );
        assert!(custom_output.is_file());
        assert_ne!(custom_output, occupied);
        assert_eq!(fs::read(occupied).unwrap(), b"pre-existing output");
        assert_eq!(
            custom_output.parent().unwrap().file_name().unwrap(),
            "_JXLBC_Output"
        );
        assert_eq!(custom_saved.states[&ids[2]], QueueState::Failed);
        assert_eq!(custom_saved.states[&high_id], QueueState::Succeeded);
        let high_output = PathBuf::from(
            custom_saved.results[&high_id]["outputPath"]
                .as_str()
                .unwrap(),
        );
        assert!(high_output.is_file());
        assert_ne!(high_output, high_occupied);
        assert_eq!(
            fs::read(high_occupied).unwrap(),
            b"existing high-bit output"
        );
        assert!(high_output
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("src-10bit"));
        assert_eq!(fs::read(high_depth).unwrap(), before_high_depth);
        super::assert_scratch_batches_removed(&root, 2);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[ignore = "requires explicitly supplied JXL source"]
    fn reencodes_real_jxl_in_authorized_batch_without_touching_original() {
        let source = PathBuf::from(std::env::var_os("JXL_TEST_JXL_SOURCE").unwrap());
        let root = std::env::temp_dir().join(format!("jxl-input-batch-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let output = root.join("output"); fs::create_dir(&output).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
        let encoder = bin.join("cjxl.exe"); let decoder = bin.join("djxl.exe"); let inspector = bin.join("jxlinfo.exe");
        let magick = bin.join("imagemagick/magick.exe");
        let pt = Tools { encoder: &encoder, decoder: &decoder, inspector: &inspector };
        let jt = JpegTools { encoder: &encoder, decoder: &decoder };
        let cancel = AtomicBool::new(false);
        let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let id = uuid::Uuid::new_v4().to_string();
        let mut raw = serde_json::to_value(safe_settings()).unwrap();
        raw["outputMode"] = json!("specific"); raw["outputDir"] = json!(output);
        raw["existingAction"] = json!("rename-new"); raw["appendNames"] = json!(true);
        let compare = std::env::var_os("JXL_TEST_COMPARE").is_some();
        let comparison_disabled = std::env::var_os("JXL_TEST_COMPARE_DISABLED").is_some();
        if compare || comparison_disabled {
            raw["preset"] = json!("near-lossless"); raw["distance"] = json!(0.1);
            raw["mathMode"] = json!("vardct"); raw["forceVardct"] = json!(true);
            raw["compareNearLossless"] = json!(!comparison_disabled);
        }
        let settings = Settings::parse(raw).unwrap();
        let grants = crate::output_directory_grants::OutputDirectoryGrants::default();
        grants.grant_picked(output.clone()).unwrap();
        let relative = |_: &str| Ok(PathBuf::new());
        let report = run_resolved_observed_with_layout(|_| Ok(source.clone()), Some(&relative), Some(&grants), None, None,
            std::slice::from_ref(&id), &settings, &crate::per_file_settings::Choices::default(),
            root.join("checkpoint.json"), &root.join("journal"), &root, &magick, &pt, &jt,
            &BatchControl::new(), &cancel, false, |_| {}).unwrap();
        assert!(matches!(report.results.items[0], Some(crate::batch_scheduler::JobResult::Success(crate::checkpointed_batch::Completed::Success(_)))));
        let saved = QueueCheckpoint::new(root.join("checkpoint.json")).read().unwrap().unwrap();
        let result = PathBuf::from(saved.results[&id]["outputPath"].as_str().unwrap());
        assert!(result.is_file());
        if compare {
            let expect_near = std::env::var_os("JXL_TEST_EXPECT_NEAR").is_some();
            assert_eq!(saved.results[&id]["comparisonWon"], !expect_near, "{:?}", saved.results);
            assert!(result.file_name().unwrap().to_string_lossy().contains(if expect_near { "d0-1" } else { "pixel lossless d0" }));
            let message = saved.results[&id]["message"].as_str().unwrap();
            if expect_near {
                assert_eq!(message, "Converted.");
            } else {
                assert!(message.contains("within the configured size limit"));
            }
        }
        if source.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("jxl")) {
            assert!(!result.file_name().unwrap().to_string_lossy().contains("sRGB-assumed"));
        }
        if comparison_disabled {
            assert!(result.file_name().unwrap().to_string_lossy().contains("d0-1"));
            assert_ne!(saved.results[&id]["comparisonWon"], true);
        }
        assert_eq!(fs::read_dir(&output).unwrap().count(), 1);
        assert_eq!(SourceSnapshot::capture(&source, &cancel).unwrap().identity, identity);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn authorized_mixed_batch_runs_and_failures_do_not_create_checkpoint() {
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
        let root = std::env::temp_dir().join(format!("jxl-mixed-service-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let png = root.join("a.png");
        let jpg = root.join("b.jpg");
        let bad = root.join("c.notcatalog");
        fs::write(&png, PNG).unwrap();
        fs::write(&bad, b"unsupported").unwrap();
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
        let (a, b, c) = (
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
        );
        let paths: HashMap<_, _> = [
            (a.clone(), png.clone()),
            (b.clone(), jpg.clone()),
            (c.clone(), bad.clone()),
        ]
        .into();
        let resolver = |id: &str| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "not authorized"))
        };
        let pt = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let jt = JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        };
        let checkpoint = root.join("checkpoint.json");
        let attempt = |ids: &[String], settings: &Settings| {
            run_resolved(
                resolver,
                ids,
                settings,
                checkpoint.clone(),
                &root.join("journal"),
                &root,
                &magick,
                &pt,
                &jt,
                &BatchControl::new(),
                &cancel,
                |_| {},
            )
        };
        assert!(attempt(&[a.clone(), c], &safe_settings()).is_err());
        assert!(!checkpoint.exists());
        assert!(attempt(
            &[a.clone(), uuid::Uuid::new_v4().to_string()],
            &safe_settings()
        )
        .is_err());
        assert!(!checkpoint.exists());
        let mut disallowed = serde_json::to_value(safe_settings()).unwrap();
        disallowed["originalAction"] = json!("move");
        assert_eq!(
            attempt(
                &[a.clone(), b.clone()],
                &Settings::parse(disallowed).unwrap()
            )
            .err()
            .unwrap()
            .kind(),
            io::ErrorKind::Unsupported
        );
        assert!(!checkpoint.exists());
        let report = attempt(&[a.clone(), b.clone()], &safe_settings()).unwrap();
        assert!(!report.results.cancelled);
        assert_eq!(report.results.items.len(), 2);
        assert!(report.results.items.iter().all(|r| matches!(
            r,
            Some(crate::batch_scheduler::JobResult::Success(
                crate::checkpointed_batch::Completed::Success(_)
            ))
        )));
        let saved = QueueCheckpoint::new(checkpoint.clone())
            .read()
            .unwrap()
            .unwrap();
        assert_eq!(saved.states[&a], QueueState::Succeeded);
        assert_eq!(saved.states[&b], QueueState::Succeeded);
        assert_eq!(saved.identities.len(), 2);
        assert_eq!(fs::read(&png).unwrap(), PNG);
        assert_eq!(fs::read(&jpg).unwrap(), original);
        assert!(attempt(&[a, b], &safe_settings()).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mixed_png_bmp_and_jfif_require_srgb_and_preserve_originals() {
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
        let root = std::env::temp_dir().join(format!("jxl-mixed-pixels-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let (png, bmp, jpg) = (root.join("a.png"), root.join("b.bmp"), root.join("c.jpg"));
        fs::write(&png, PNG).unwrap();
        let mut bmp_bytes = vec![0u8; 70];
        bmp_bytes[..2].copy_from_slice(b"BM");
        bmp_bytes[2..6].copy_from_slice(&70u32.to_le_bytes());
        bmp_bytes[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp_bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp_bytes[18..22].copy_from_slice(&2i32.to_le_bytes());
        bmp_bytes[22..26].copy_from_slice(&2i32.to_le_bytes());
        bmp_bytes[26..28].copy_from_slice(&1u16.to_le_bytes());
        bmp_bytes[28..30].copy_from_slice(&24u16.to_le_bytes());
        bmp_bytes[34..38].copy_from_slice(&16u32.to_le_bytes());
        bmp_bytes[54..62].copy_from_slice(&[255, 0, 0, 255, 255, 255, 0, 0]);
        bmp_bytes[62..70].copy_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
        fs::write(&bmp, &bmp_bytes).unwrap();
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "4x4".into(),
                "xc:red".into(),
                "-interlace".into(),
                "none".into(),
                jpg.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let jpeg_bytes = fs::read(&jpg).unwrap();
        let ids: Vec<_> = (0..3).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        let paths: HashMap<_, _> = [
            (ids[0].clone(), png.clone()),
            (ids[1].clone(), bmp.clone()),
            (ids[2].clone(), jpg.clone()),
        ]
        .into();
        let resolve = |id: &str| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "not authorized"))
        };
        let mut value = serde_json::to_value(safe_settings()).unwrap();
        value["effort"] = json!(3);
        value["forceVardct"] = json!(true);
        value["assumeUntaggedSrgb"] = json!(false);
        let pt = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let jt = JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        };
        let checkpoint = root.join("checkpoint.json");
        let call = |settings: &Settings| {
            run_resolved(
                resolve,
                &ids,
                settings,
                checkpoint.clone(),
                &root.join("journal"),
                &root,
                &magick,
                &pt,
                &jt,
                &BatchControl::new(),
                &cancel,
                |_| {},
            )
        };
        let first = call(&Settings::parse(value.clone()).unwrap()).unwrap();
        assert!(matches!(
            first.results.items[0],
            Some(crate::batch_scheduler::JobResult::Success(
                crate::checkpointed_batch::Completed::Success(_)
            ))
        ));
        for item in &first.results.items[1..] {
            assert!(matches!(
                item,
                Some(crate::batch_scheduler::JobResult::Failure(_))
            ));
        }
        fs::remove_file(&checkpoint).unwrap();
        fs::remove_file(root.join("a.jxl")).unwrap();
        value["assumeUntaggedSrgb"] = json!(true);
        let report = call(&Settings::parse(value).unwrap()).unwrap();
        assert!(report.results.items.iter().all(|r| matches!(
            r,
            Some(crate::batch_scheduler::JobResult::Success(
                crate::checkpointed_batch::Completed::Success(_)
            ))
        )));
        assert_eq!(fs::read(png).unwrap(), PNG);
        assert_eq!(fs::read(bmp).unwrap(), bmp_bytes);
        assert_eq!(fs::read(jpg).unwrap(), jpeg_bytes);
        assert!(root.join("a.jxl").exists());
        assert!(root.join("b.jxl").exists());
        assert!(root.join("c.jxl").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
#[cfg(all(test, windows))]
#[path = "avif_mixed_tests.rs"]
mod avif_mixed_tests;
#[cfg(all(test, windows))]
#[path = "mixed_stress_tests.rs"]
mod mixed_stress_tests;

#[cfg(all(test, windows))]
#[path = "mixed_tiff_tests.rs"]
mod mixed_tiff_tests;

#[cfg(all(test, windows))]
#[path = "mixed_tga_tests.rs"]
mod mixed_tga_tests;

#[cfg(all(test, windows))]
#[path = "mixed_bmp_tests.rs"]
mod mixed_bmp_tests;

#[cfg(all(test, windows))]
#[path = "mixed_comparison_tests.rs"]
mod mixed_comparison_tests;
#[cfg(all(test, windows))]
#[path = "mixed_gif_tests.rs"]
mod mixed_gif_tests;
#[cfg(all(test, windows))]
#[path = "mixed_still_tests.rs"]
mod mixed_still_tests;
