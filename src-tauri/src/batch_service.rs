//! Private restricted PNG batch service. This is not an IPC endpoint.
//! Only catalog IDs cross the authorization boundary; originals are untouched.

use crate::{
    batch_scheduler::{BatchControl, BatchEvent},
    checkpoint::{Checkpoint, QueueCheckpoint, QueueState},
    drop_intake::DropState,
    pixel_conversion::{PngEncoding, Tools},
    png_batch::{self, PngJob},
    resource_monitor::ResourceReserves,
    settings::Settings,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub struct PngBatchSettings {
    workers: usize,
    timeout: Duration,
    encoding: PngEncoding,
    reserves: ResourceReserves,
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::checkpointed_batch::Completed;
    use std::{collections::HashMap, fs};
    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0, 0, 0, 12,
        73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0,
        0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    #[test]
    fn authorized_fixture_converts_and_existing_checkpoint_blocks_restart() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (encoder, decoder, inspector) = (
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if !encoder.is_file() || !decoder.is_file() || !inspector.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-service-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let input = root.join("source.png");
        fs::write(&input, PNG).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let authorized: HashMap<_, _> = [(id.clone(), input.clone())].into();
        let resolve = |id: &str| {
            authorized
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "not authorized"))
        };
        let settings = PngBatchSettings::new(2, Duration::from_secs(30)).unwrap();
        let tools = Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let checkpoint = root.join("checkpoint.json");
        let mut events = Vec::new();
        let output = run_resolved(
            resolve,
            std::slice::from_ref(&id),
            &settings,
            checkpoint.clone(),
            &root.join("journal"),
            &tools,
            &BatchControl::new(),
            &AtomicBool::new(false),
            |e| events.push(e),
        )
        .unwrap();
        assert!(matches!(
            output.results.items[0],
            Some(crate::batch_scheduler::JobResult::Success(
                Completed::Success(_)
            ))
        ));
        assert!(matches!(
            events.first(),
            Some(BatchEvent::Started { total: 1 })
        ));
        assert!(matches!(
            events.last(),
            Some(BatchEvent::Finished { completed: 1, .. })
        ));
        assert!(root.join("source.jxl").is_file());
        assert_eq!(fs::read(&input).unwrap(), PNG);
        let existing_bytes = fs::read(root.join("source.jxl")).unwrap();
        let skipped = run_resolved(
            |_| Ok(input.clone()),
            std::slice::from_ref(&id),
            &settings,
            root.join("skip.json"),
            &root.join("journal"),
            &Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &BatchControl::new(),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(matches!(
            skipped.results.items[0],
            Some(crate::batch_scheduler::JobResult::Success(
                Completed::Skipped(None)
            ))
        ));
        assert_eq!(fs::read(root.join("source.jxl")).unwrap(), existing_bytes);
        let original_identity =
            crate::source_identity::SourceSnapshot::capture(&input, &AtomicBool::new(false))
                .unwrap()
                .identity;
        let mut recovery = QueueCheckpoint::new(checkpoint.clone())
            .read()
            .unwrap()
            .unwrap();
        recovery.results.clear();
        let observation = |identity| {
            [(
                id.clone(),
                crate::queue_recovery::Observation {
                    path: input.to_string_lossy().into_owned(),
                    identity,
                },
            )]
            .into()
        };
        for (state, expected) in [
            (
                QueueState::Pending,
                crate::queue_recovery::Disposition::PendingNeedsApproval,
            ),
            (
                QueueState::Active,
                crate::queue_recovery::Disposition::InterruptedNeedsApproval,
            ),
        ] {
            recovery.states.insert(id.clone(), state);
            let bytes = serde_json::to_vec(&recovery).unwrap();
            let assessed =
                crate::queue_recovery::assess(&bytes, &observation(original_identity.clone()))
                    .unwrap();
            assert_eq!(assessed.entries[0].disposition, expected);
            let mut changed = original_identity.clone();
            changed.size += 1;
            let assessed = crate::queue_recovery::assess(&bytes, &observation(changed)).unwrap();
            assert_eq!(
                assessed.entries[0].disposition,
                crate::queue_recovery::Disposition::IdentityUnverified
            );
        }
        fs::write(&input, b"changed input").unwrap();
        let changed =
            crate::source_identity::SourceSnapshot::capture(&input, &AtomicBool::new(false))
                .unwrap()
                .identity;
        let assessed = crate::queue_recovery::assess(
            &serde_json::to_vec(&recovery).unwrap(),
            &observation(changed),
        )
        .unwrap();
        assert_eq!(
            assessed.entries[0].disposition,
            crate::queue_recovery::Disposition::IdentityUnverified
        );
        let conversion = crate::pixel_conversion::convert_png_checked(
            &input,
            &root,
            &root.join("journal"),
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &AtomicBool::new(false),
            Duration::from_secs(30),
            Some(&original_identity),
        );
        assert!(matches!(conversion, Err(ref e) if e.to_string().contains("Source changed since")));
        assert_eq!(fs::read(&input).unwrap(), b"changed input");
        let err = match run_resolved(
            resolve,
            &[id],
            &settings,
            checkpoint,
            &root.join("journal"),
            &tools,
            &BatchControl::new(),
            &AtomicBool::new(false),
            |_| {},
        ) {
            Err(e) => e,
            Ok(_) => panic!("existing checkpoint accepted"),
        };
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_invalid_limits() {
        assert!(PngBatchSettings::new(0, Duration::from_secs(3)).is_err());
        assert!(PngBatchSettings::new(1, Duration::ZERO).is_err());
        let mut encoder = PngEncoding::default().encoder().clone();
        encoder.alpha_distance = 25.1;
        assert!(PngEncoding::new(encoder, 1).is_err());
        let mut encoder = PngEncoding::default().encoder().clone();
        encoder.faster_decoding = 5;
        assert!(PngEncoding::new(encoder, 1).is_err());
        let mut encoder = PngEncoding::default().encoder().clone();
        encoder.output_bit_depth = crate::encoder_arguments::OutputBitDepth::Bits(9);
        assert!(PngEncoding::new(encoder, 1).is_err());
    }

    #[test]
    fn global_adapter_rejects_unsupported_options_and_keeps_supported_values() {
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        value["originalAction"] = json!("keep");
        value["protectedOriginalAction"] = json!("keep");
        value["keepOriginalIfNotSmaller"] = json!(false);
        value["outputMode"] = json!("original");
        value["existingAction"] = json!("skip");
        value["appendNames"] = json!(false);
        value["copyOutputCreationTime"] = json!(false);
        value["copyOutputModifiedTime"] = json!(false);
        value["encoderThreads"] = json!(2);
        value["distance"] = json!(1.5);
        value["effort"] = json!(5);
        value["progressive"] = json!(true);
        value["alphaDistance"] = json!(1);
        value["outputBitDepth"] = json!(12);
        value["minFreeDiskMiB"] = json!(300);
        value["minFreeMemoryMiB"] = json!(700);
        value["estimatedJobMemoryMiB"] = json!(900);
        let adapted =
            PngBatchSettings::from_global(&Settings::parse(value.clone()).unwrap()).unwrap();
        assert_eq!(adapted.encoding.encoder().distance, 1.5);
        assert_eq!(adapted.encoding.encoder().effort, 5);
        assert!(adapted.encoding.encoder().progressive);
        assert_eq!(adapted.encoding.encoder().alpha_distance, 1.0);
        assert_eq!(adapted.encoding.encoder().output_bit_depth.resolve(8), 12);
        assert_eq!(adapted.encoding.threads(), 2);
        assert_eq!(adapted.reserves.disk_mib(), 300);
        assert_eq!(adapted.reserves.memory_mib(), 700);
        assert_eq!(adapted.reserves.job_memory_mib(), 900);
        let mut retain_if_larger = value.clone();
        retain_if_larger["keepOriginalIfNotSmaller"] = json!(true);
        assert!(PngBatchSettings::from_global(&Settings::parse(retain_if_larger).unwrap()).is_ok());
        for (key, invalid) in [
            ("originalAction", json!("move")),
            ("protectedOriginalAction", json!("archive")),
            ("outputMode", json!("subfolder")),
            ("existingAction", json!("overwrite")),
            ("appendNames", json!(true)),
            ("outputSuffix", json!("x")),
            ("copyOutputModifiedTime", json!(true)),
        ] {
            let mut altered = value.clone();
            altered[key] = invalid;
            assert!(
                PngBatchSettings::from_global(&Settings::parse(altered).unwrap()).is_err(),
                "{key} must be rejected"
            );
        }
        let mut automatic = value.clone();
        automatic["encoderThreads"] = json!("auto");
        let automatic =
            PngBatchSettings::from_global(&Settings::parse(automatic).unwrap()).unwrap();
        let logical = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1);
        assert_eq!(
            automatic.encoding.threads(),
            crate::cpu_info::balanced_encoder_threads(logical, adapted.workers) as i32
        );
    }

    #[test]
    fn lossy_settings_are_encoded_verified_and_recorded() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (encoder, decoder, inspector) = (
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if !encoder.is_file() || !decoder.is_file() || !inspector.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-lossy-service-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let input = root.join("source.png");
        fs::write(&input, PNG).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let mut settings = PngEncoding::default().encoder().clone();
        settings.distance = 1.5;
        settings.effort = 5;
        settings.math_mode = "vardct".into();
        settings.output_bit_depth = crate::encoder_arguments::OutputBitDepth::Bits(8);
        let settings = PngBatchSettings::new(1, Duration::from_secs(30))
            .unwrap()
            .with_encoding(PngEncoding::new(settings, 2).unwrap())
            .with_reserves(
                ResourceReserves::new(128, 256)
                    .unwrap()
                    .with_job_memory_mib(256)
                    .unwrap(),
            );
        let checkpoint = root.join("checkpoint.json");
        let result = run_resolved(
            |requested| {
                if requested == id {
                    Ok(input.clone())
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "unauthorized",
                    ))
                }
            },
            std::slice::from_ref(&id),
            &settings,
            checkpoint.clone(),
            &root.join("journal"),
            &Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &BatchControl::new(),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(matches!(
            result.results.items[0],
            Some(crate::batch_scheduler::JobResult::Success(
                Completed::Success(_)
            ))
        ));
        let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
        assert_eq!(saved.settings["distance"], json!(1.5));
        assert_eq!(saved.settings["effort"], json!(5));
        assert_eq!(saved.settings["encoderThreads"], json!(2));
        assert_eq!(saved.settings["estimatedJobMemoryMiB"], json!(256));
        assert_eq!(saved.settings["minFreeDiskMiB"], json!(128));
        assert_eq!(saved.settings["minFreeMemoryMiB"], json!(256));
        assert_eq!(
            saved.results[&id]["outputPath"],
            json!(root.join("source.jxl"))
        );
        assert_eq!(fs::read(&input).unwrap(), PNG);
        let control = BatchControl::new();
        control.cancel();
        let cancelled_path = root.join("cancelled.json");
        let cancelled = run_resolved(
            |_| panic!("cancelled batch must not resolve files"),
            std::slice::from_ref(&id),
            &settings,
            cancelled_path.clone(),
            &root.join("journal"),
            &Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &control,
            &AtomicBool::new(false),
            |_| {},
        );
        assert!(matches!(cancelled, Err(ref e) if e.kind() == io::ErrorKind::Interrupted));
        assert!(!cancelled_path.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
impl PngBatchSettings {
    pub(crate) fn parts(&self) -> (usize, Duration, ResourceReserves, &PngEncoding) {
        (self.workers, self.timeout, self.reserves, &self.encoding)
    }
    pub(crate) fn matches_run(
        &self,
        workers: usize,
        timeout: Duration,
        reserves: ResourceReserves,
        encoding: &PngEncoding,
    ) -> bool {
        let path = std::path::Path::new("input.png");
        let out = std::path::Path::new("output.jxl");
        self.workers == workers
            && self.timeout == timeout
            && self.reserves == reserves
            && self.encoding.assumes_untagged_srgb() == encoding.assumes_untagged_srgb()
            && crate::encoder_arguments::encoder_arguments(
                path,
                out,
                self.encoding.encoder(),
                self.encoding.threads(),
                false,
            ) == crate::encoder_arguments::encoder_arguments(
                path,
                out,
                encoding.encoder(),
                encoding.threads(),
                false,
            )
    }
    pub fn new(workers: usize, timeout: Duration) -> io::Result<Self> {
        if !(1..=32).contains(&workers)
            || timeout < Duration::from_secs(1)
            || timeout > Duration::from_secs(86400)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid batch resource limits",
            ));
        }
        Ok(Self {
            workers,
            timeout,
            encoding: PngEncoding::default(),
            reserves: ResourceReserves::default(),
        })
    }

    pub fn with_encoding(mut self, encoding: PngEncoding) -> Self {
        self.encoding = encoding;
        self
    }
    pub fn with_reserves(mut self, reserves: ResourceReserves) -> Self {
        self.reserves = reserves;
        self
    }

    /// The mixed path has a separate checked output planner. Normalize only
    /// options handled by that planner before applying the narrow encoder gate.
    pub fn from_global_mixed(settings: &Settings) -> io::Result<Self> {
        let mut value = serde_json::to_value(settings).map_err(io::Error::other)?;
        if !matches!(
            value["outputMode"].as_str(),
            Some("original" | "subfolder" | "specific")
        ) || !matches!(
            value["existingAction"].as_str(),
            Some("skip" | "rename-new" | "overwrite" | "rename-old")
        ) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Unsupported output plan",
            ));
        }
        value["outputMode"] = json!("original");
        value["existingAction"] = json!("skip");
        value["appendNames"] = json!(false);
        value["outputPrefix"] = json!("");
        value["outputSuffix"] = json!("");
        value["copyOutputCreationTime"] = json!(false);
        value["copyOutputModifiedTime"] = json!(false);
        let normalized = Settings::parse(value).map_err(io::Error::other)?;
        let mut result = Self::from_global(&normalized)?;
        let assume = serde_json::to_value(settings).map_err(io::Error::other)?
            ["assumeUntaggedSrgb"]
            .as_bool()
            .ok_or_else(|| io::Error::other("Invalid PNG color assumption"))?;
        result.encoding = result.encoding.with_untagged_srgb(assume);
        Ok(result)
    }
    /// Convert validated global settings only when this experimental path can
    /// actually honor them. No source action or naming behavior is inferred.
    pub fn from_global(settings: &Settings) -> io::Result<Self> {
        let value = serde_json::to_value(settings).map_err(io::Error::other)?;
        let unsupported = |message| io::Error::new(io::ErrorKind::Unsupported, message);
        if value["originalAction"] != "keep"
            || (value["protectOriginals"] == true && value["protectedOriginalAction"] != "keep")
        {
            return Err(unsupported(
                "Original-file actions are unsupported in the PNG batch path",
            ));
        }
        if value["outputMode"] != "original"
            || value["existingAction"] != "skip"
            || value["appendNames"] != false
            || value["outputPrefix"] != ""
            || value["outputSuffix"] != ""
            || value["copyOutputCreationTime"] != false
            || value["copyOutputModifiedTime"] != false
        {
            return Err(unsupported("Selected output naming, destination, collision, or timestamp option is unsupported"));
        }
        let workers = usize::try_from(
            value["maxJobs"]
                .as_u64()
                .ok_or_else(|| unsupported("Invalid worker count"))?,
        )
        .map_err(io::Error::other)?;
        let threads = if value["encoderThreads"] == "auto" {
            let logical = std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1);
            crate::cpu_info::balanced_encoder_threads(logical, workers) as i64
        } else {
            value["encoderThreads"]
                .as_i64()
                .ok_or_else(|| unsupported("Invalid encoder thread count"))?
        };
        let encoder: crate::encoder_arguments::EncoderSettings =
            serde_json::from_value(value.clone()).map_err(io::Error::other)?;
        let encoding =
            PngEncoding::new(encoder, i32::try_from(threads).map_err(io::Error::other)?)?;
        let reserves = ResourceReserves::new(
            value["minFreeDiskMiB"]
                .as_u64()
                .ok_or_else(|| unsupported("Invalid disk reserve"))?,
            value["minFreeMemoryMiB"]
                .as_u64()
                .ok_or_else(|| unsupported("Invalid memory reserve"))?,
        )?
        .with_job_memory_mib(
            value["estimatedJobMemoryMiB"]
                .as_u64()
                .ok_or_else(|| unsupported("Invalid per-job memory estimate"))?,
        )?;
        let minutes = value["encoderTimeoutMinutes"]
            .as_u64()
            .ok_or_else(|| unsupported("Invalid timeout"))?;
        Ok(Self::new(workers, Duration::from_secs(minutes * 60))?
            .with_encoding(encoding)
            .with_reserves(reserves))
    }
}

/// Checkpoint path and journal directory must be trusted app-owned locations.
/// Existing checkpoints, including completed ones, require explicit review.
pub fn run<G: FnMut(BatchEvent)>(
    catalog: &DropState,
    ids: &[String],
    settings: &PngBatchSettings,
    checkpoint_path: PathBuf,
    journal_dir: &Path,
    tools: &Tools<'_>,
    control: &BatchControl,
    cancel: &AtomicBool,
    event: G,
) -> io::Result<png_batch::PngBatchReport> {
    run_resolved(
        |id| catalog.resolve_id(id).map_err(io::Error::other),
        ids,
        settings,
        checkpoint_path,
        journal_dir,
        tools,
        control,
        cancel,
        event,
    )
}

fn run_resolved<F, G>(
    resolve: F,
    ids: &[String],
    settings: &PngBatchSettings,
    checkpoint_path: PathBuf,
    journal_dir: &Path,
    tools: &Tools<'_>,
    control: &BatchControl,
    cancel: &AtomicBool,
    event: G,
) -> io::Result<png_batch::PngBatchReport>
where
    F: Fn(&str) -> io::Result<PathBuf>,
    G: FnMut(BatchEvent),
{
    if cancel.load(Ordering::Acquire) || control.is_cancelled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Batch cancelled before acceptance",
        ));
    }
    if ids.is_empty()
        || ids.len() > 10_000
        || !checkpoint_path.is_absolute()
        || !journal_dir.is_absolute()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid batch request",
        ));
    }
    let checkpoint = QueueCheckpoint::new(checkpoint_path);
    if checkpoint.read()?.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Review the existing batch checkpoint first",
        ));
    }
    let mut unique_ids = HashSet::new();
    let mut unique_paths = HashSet::new();
    let mut jobs = Vec::with_capacity(ids.len());
    let mut files = Vec::with_capacity(ids.len());
    let mut states = BTreeMap::new();
    let mut identities = BTreeMap::new();
    for id in ids {
        if cancel.load(Ordering::Acquire) || control.is_cancelled() {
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
        let source = resolve(id)?;
        if !source.is_absolute()
            || !source
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("png"))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Only authorized PNG inputs are supported",
            ));
        }
        let key = source.to_string_lossy().to_lowercase();
        if !unique_paths.insert(key) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Duplicate source",
            ));
        }
        let directory = source
            .parent()
            .ok_or_else(|| io::Error::other("Input directory missing"))?;
        let name = source
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| io::Error::other("Invalid input filename"))?;
        let snapshot = crate::source_identity::SourceSnapshot::capture(&source, cancel)?;
        let identity = snapshot.identity.clone();
        let size = identity.size;
        identities.insert(
            id.clone(),
            serde_json::to_value(&identity).map_err(io::Error::other)?,
        );
        let destination = source.with_extension("jxl");
        files.push(json!({"id":id,"path":source,"name":name,"directory":directory,"extension":".png","size":size}));
        states.insert(id.clone(), QueueState::Pending);
        jobs.push(PngJob {
            id: id.clone(),
            source,
            destination,
            journal_dir: journal_dir.to_owned(),
            expected_identity: identity,
        });
    }
    // Avoid duplicate outputs even if input names differ only by case.
    let mut outputs = HashSet::new();
    if jobs
        .iter()
        .any(|job| !outputs.insert(job.destination.to_string_lossy().to_lowercase()))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Duplicate planned output",
        ));
    }
    let mut actual = serde_json::to_value(Settings::defaults("", 4)).map_err(io::Error::other)?;
    let encoder = settings.encoding.encoder();
    actual["distance"] = json!(encoder.distance);
    actual["effort"] = json!(encoder.effort);
    actual["maxJobs"] = json!(settings.workers);
    actual["minFreeDiskMiB"] = json!(settings.reserves.disk_mib());
    actual["minFreeMemoryMiB"] = json!(settings.reserves.memory_mib());
    actual["estimatedJobMemoryMiB"] = json!(settings.reserves.job_memory_mib());
    actual["mathMode"] = json!(if encoder.distance == 0.0 {
        "modular"
    } else {
        &encoder.math_mode
    });
    actual["forceVardct"] = json!(encoder.force_vardct);
    actual["encoderThreads"] = json!(settings.encoding.threads());
    actual["encoderTimeoutMinutes"] = json!((settings.timeout.as_secs() + 59) / 60);
    actual["outputBitDepth"] = json!(8);
    actual["keepOriginalIfNotSmaller"] = json!(false);
    actual["jpegFallback"] = json!(false);
    actual["copyOutputCreationTime"] = json!(false);
    actual["copyOutputModifiedTime"] = json!(false);
    actual["originalAction"] = json!("keep");
    actual["existingAction"] = json!("skip");
    actual["appendNames"] = json!(false);
    actual["outputMode"] = json!("original");
    let checked = Settings::parse(actual).map_err(io::Error::other)?;
    if cancel.load(Ordering::Acquire) || control.is_cancelled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Batch cancelled before acceptance",
        ));
    }
    checkpoint.begin(Checkpoint {
        version: 1,
        settings: serde_json::to_value(checked).map_err(io::Error::other)?,
        files,
        states,
        modified: BTreeMap::new(),
        results: BTreeMap::new(),
        identities,
    })?;
    png_batch::run(
        jobs,
        settings.workers,
        control,
        &checkpoint,
        tools,
        cancel,
        settings.timeout,
        settings.reserves,
        &settings.encoding,
        event,
    )
    .map_err(io::Error::other)
}
