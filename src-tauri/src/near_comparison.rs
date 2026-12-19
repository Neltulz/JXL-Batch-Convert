//! Choose between verified stages before either reaches the publication barrier.
use crate::{pixel_conversion::PngEncoding, png_batch::ComparisonPlan};
use std::{
    io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub(crate) fn enabled(
    settings: &serde_json::Value,
    per_file: Option<&crate::per_file_settings::EncodingOverride>,
) -> bool {
    settings["compareNearLossless"] == true
        && per_file
            .and_then(|v| v.distance)
            .or_else(|| settings["distance"].as_f64())
            .is_some_and(|d| d > 0.0)
}

pub(crate) struct CpuPlan {
    pub workers: usize,
    pub parallel: bool,
    pub encoder_threads: Option<i32>,
}

impl CpuPlan {
    pub fn new(
        settings: &serde_json::Value,
        workers: usize,
        files: usize,
        comparing: bool,
        logical: usize,
    ) -> Self {
        let manual = settings["encoderThreads"].as_u64().map(|n| n as usize);
        if !comparing || logical < 2 || manual.is_some_and(|threads| threads < 2) {
            return Self {
                workers,
                parallel: false,
                encoder_threads: None,
            };
        }
        // Each active comparison has two encoders. Respect the manual per-job
        // thread budget, or divide available cores among the active pairs.
        let slots = workers.min(files.max(1)).min(logical / 2);
        let per_encoder = manual.map_or(logical / (2 * slots), |n| n / 2).clamp(1, 64);
        Self {
            workers: slots.min((logical / (2 * per_encoder)).max(1)),
            parallel: true,
            encoder_threads: Some(per_encoder as i32),
        }
    }
}

pub(crate) struct Comparison<'a> {
    pub threshold_percent: u8,
    pub parallel: bool,
    pub plan: ComparisonPlan<'a>,
    pub sizes: Option<(u64, u64)>,
    pub occupied: bool,
}

pub(crate) trait Candidate {
    fn bytes(&self) -> u64;
    fn discard_candidate(self) -> io::Result<()>;
}

impl Candidate for crate::pixel_conversion::ConvertedStage {
    fn bytes(&self) -> u64 {
        self.output_bytes()
    }
    fn discard_candidate(self) -> io::Result<()> {
        self.discard()
    }
}

pub(crate) fn lossless(encoding: &PngEncoding) -> io::Result<PngEncoding> {
    let mut settings = encoding.encoder().clone();
    settings.distance = 0.0;
    settings.math_mode = "modular".into();
    settings.noise = false;
    settings.output_bit_depth = crate::encoder_arguments::OutputBitDepth::Auto;
    settings.alpha_distance = 0.0;
    settings.keep_invisible = true;
    Ok(PngEncoding::new(settings, encoding.threads())?
        .with_untagged_srgb(encoding.assumes_untagged_srgb()))
}

pub(crate) fn output_budget(bytes: u64, comparing: bool) -> u64 {
    if comparing {
        bytes.saturating_mul(2)
    } else {
        bytes
    }
}

pub(crate) enum Winner<N, L> {
    Near(N),
    Lossless(L),
}

/// Whole-job reservations already include both output files. Concurrent
/// candidates also need room for both decoders and scratch files.
pub(crate) fn pair_resources(
    mut needed: crate::resource_estimate::JobResources,
    comparison: Option<&Comparison<'_>>,
) -> crate::resource_estimate::JobResources {
    if comparison.is_some_and(|c| c.parallel) {
        needed.memory_bytes = needed.memory_bytes.saturating_mul(2);
        needed.temporary_bytes = needed.temporary_bytes.saturating_mul(2);
    }
    needed
}

fn prefer_lossless(lossy: u64, exact: u64, percent: u8) -> bool {
    u128::from(exact) * 100 <= u128::from(lossy) * (100 + u128::from(percent))
}

impl Comparison<'_> {
    pub fn won(&self) -> bool {
        self.sizes
            .is_some_and(|(near, lossless)| prefer_lossless(near, lossless, self.threshold_percent))
    }

    pub fn encode<N: Candidate, L: Candidate + Send>(
        &mut self,
        encode_lossy: impl FnOnce() -> io::Result<N>,
        encode_lossless: impl FnOnce() -> io::Result<L> + Send,
        destination: &Path,
        cancel: &AtomicBool,
    ) -> io::Result<Winner<N, L>> {
        match self.encode_stages(encode_lossy, encode_lossless, cancel)? {
            Winner::Lossless(stage) => self
                .activate(stage, destination, cancel)
                .map(Winner::Lossless),
            near => Ok(near),
        }
    }

    /// JPEG comparisons defer the destination change until the transcode has
    /// also been verified and compared against the smaller original candidate.
    pub(crate) fn encode_stages<N: Candidate, L: Candidate + Send>(
        &mut self,
        encode_lossy: impl FnOnce() -> io::Result<N>,
        encode_lossless: impl FnOnce() -> io::Result<L> + Send,
        cancel: &AtomicBool,
    ) -> io::Result<Winner<N, L>> {
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Comparison cancelled",
            ));
        }
        if !self.parallel {
            return self.choose(encode_lossy()?, encode_lossless, cancel);
        }
        #[cfg(windows)]
        let encode_lossless = crate::batch_staging::inherit(encode_lossless);
        let (near, exact) = std::thread::scope(|scope| -> io::Result<_> {
            let worker = std::thread::Builder::new()
                .name("jxl-pixel-lossless".into())
                .spawn_scoped(scope, encode_lossless)?;
            let near = encode_lossy();
            let exact = worker
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("Lossless encoder stopped")));
            Ok((near, exact))
        })?;
        // Drain both workers before cleanup, even if one failed or was cancelled.
        match (near, exact) {
            (Ok(near), Ok(exact)) => {
                let baseline = near.bytes();
                self.select_verified(near, exact, baseline, cancel)
            }
            (Ok(stage), Err(error)) => {
                stage.discard_candidate()?;
                Err(error)
            }
            (Err(error), Ok(stage)) => {
                stage.discard_candidate()?;
                Err(error)
            }
            (Err(error), Err(_)) => Err(error),
        }
    }

    fn choose<N: Candidate, L: Candidate>(
        &mut self,
        near: N,
        alternative: impl FnOnce() -> io::Result<L>,
        cancel: &AtomicBool,
    ) -> io::Result<Winner<N, L>> {
        let baseline = near.bytes();
        self.choose_with_baseline(near, baseline, alternative, cancel)
    }

    pub(crate) fn choose_with_baseline<N: Candidate, L: Candidate>(
        &mut self,
        near: N,
        baseline: u64,
        alternative: impl FnOnce() -> io::Result<L>,
        cancel: &AtomicBool,
    ) -> io::Result<Winner<N, L>> {
        let check = || {
            if cancel.load(Ordering::Acquire) {
                Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Comparison cancelled",
                ))
            } else {
                Ok(())
            }
        };
        let lossless = match check().and_then(|_| alternative()) {
            Ok(stage) => stage,
            Err(error) => {
                near.discard_candidate()?;
                return Err(error);
            }
        };
        self.select_verified(near, lossless, baseline, cancel)
    }

    fn select_verified<N: Candidate, L: Candidate>(
        &mut self,
        near: N,
        lossless: L,
        baseline: u64,
        cancel: &AtomicBool,
    ) -> io::Result<Winner<N, L>> {
        let check = || {
            if cancel.load(Ordering::Acquire) {
                Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Comparison cancelled",
                ))
            } else {
                Ok(())
            }
        };
        self.sizes = Some((baseline, lossless.bytes()));
        if self.won() {
            if let Err(error) = near.discard_candidate().and_then(|_| check()) {
                lossless.discard_candidate()?;
                return Err(error);
            }
            Ok(Winner::Lossless(lossless))
        } else {
            if let Err(error) = lossless.discard_candidate().and_then(|_| check()) {
                near.discard_candidate()?;
                return Err(error);
            }
            Ok(Winner::Near(near))
        }
    }

    pub(crate) fn activate<L: Candidate>(
        &mut self,
        lossless: L,
        destination: &Path,
        cancel: &AtomicBool,
    ) -> io::Result<L> {
        let mut prepare = || {
            if cancel.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Comparison cancelled",
                ));
            }
            if destination != self.plan.target {
                if !self.plan.rename_new && crate::output_collision::should_skip(self.plan.target)?
                {
                    self.occupied = true;
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "Lossless comparison output already exists",
                    ));
                }
                self.plan.checkpoint.revise_active_output(
                    self.plan.id,
                    destination,
                    self.plan.target,
                )?;
            }
            Ok(())
        };
        if let Err(error) = prepare() {
            if let Err(cleanup) = lossless.discard_candidate() {
                self.occupied = false;
                return Err(cleanup);
            }
            return Err(error);
        }
        Ok(lossless)
    }
}

pub(crate) fn select<T: Candidate + Send>(
    comparison: Option<&mut Comparison<'_>>,
    destination: &mut std::path::PathBuf,
    cancel: &AtomicBool,
    encode_lossy: impl FnOnce() -> io::Result<T>,
    encode_lossless: impl FnOnce() -> io::Result<T> + Send,
) -> io::Result<T> {
    let Some(comparison) = comparison else {
        return encode_lossy();
    };
    match comparison.encode(encode_lossy, encode_lossless, destination, cancel)? {
        Winner::Near(stage) => Ok(stage),
        Winner::Lossless(stage) => {
            *destination = comparison.plan.target.to_owned();
            Ok(stage)
        }
    }
}

pub(crate) fn discard(
    stage: crate::output_transaction::StagedOutput,
    verified: crate::output_transaction::VerifiedStage,
) -> io::Result<()> {
    let identity = verified.identity().clone();
    stage.remember_verified(&identity);
    drop(verified);
    crate::iff_preview_cleanup::candidate(&stage, &identity)
}

impl Candidate
    for (
        crate::output_transaction::StagedOutput,
        crate::output_transaction::VerifiedStage,
    )
{
    fn bytes(&self) -> u64 {
        self.1.identity().size
    }
    fn discard_candidate(self) -> io::Result<()> {
        discard(self.0, self.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    struct Stage<'a>(u64, &'a Cell<bool>);
    impl Candidate for Stage<'_> {
        fn bytes(&self) -> u64 {
            self.0
        }
        fn discard_candidate(self) -> io::Result<()> {
            assert!(!self.1.replace(true));
            Ok(())
        }
    }

    #[test]
    fn threshold_is_inclusive_and_uses_the_lossy_size_as_denominator() {
        assert!(prefer_lossless(10_000, 10_100, 1));
        assert!(!prefer_lossless(10_000, 10_101, 1));
        assert!(prefer_lossless(10_000, 10_000, 0));
        assert!(!prefer_lossless(99, 100, 1));
        assert!(prefer_lossless(u64::MAX, u64::MAX, 10));
    }

    #[test]
    fn jpeg_threshold_uses_smallest_size_without_compounding_pixel_allowance() {
        let target = std::env::temp_dir().join("comparison.jxl");
        let checkpoint = crate::checkpoint::QueueCheckpoint::new(target.with_extension("json"));
        for (lossy, pixel, jpeg, expected) in [
            (100, 101, 101, "jpeg"),
            (100, 101, 102, "pixel"),
            (150, 100, 102, "pixel"),
            (150, 100, 101, "jpeg"),
            (100, 102, 102, "lossy"),
            (100, 100, 100, "jpeg"),
        ] {
            let mut comparison = Comparison {
                plan: ComparisonPlan {
                    base: &target,
                    target: &target,
                    checkpoint: &checkpoint,
                    id: "jpeg",
                    rename_new: false,
                },
                threshold_percent: 1,
                parallel: false,
                sizes: None,
                occupied: false,
            };
            let cancel = AtomicBool::new(false);
            let a = Cell::new(false);
            let b = Cell::new(false);
            let c = Cell::new(false);
            let first = comparison
                .choose(Stage(lossy, &a), || Ok(Stage(pixel, &b)), &cancel)
                .unwrap();
            let retained = match first {
                Winner::Near(s) | Winner::Lossless(s) => s,
            };
            let winner = comparison
                .choose_with_baseline(retained, lossy.min(pixel), || Ok(Stage(jpeg, &c)), &cancel)
                .unwrap();
            assert_eq!(matches!(winner, Winner::Lossless(_)), expected == "jpeg");
            assert_eq!(
                (a.get(), b.get(), c.get()),
                (expected != "lossy", expected != "pixel", expected != "jpeg")
            );
        }
    }

    #[test]
    fn comparison_threads_respect_job_and_cpu_caps() {
        let auto = serde_json::json!({"encoderThreads": "auto"});
        let single = CpuPlan::new(&auto, 8, 1, true, 16);
        assert_eq!((single.workers, single.encoder_threads), (1, Some(8)));
        let many = CpuPlan::new(&auto, 12, 32, true, 8);
        assert_eq!((many.workers, many.encoder_threads), (4, Some(1)));
        let manual = serde_json::json!({"encoderThreads": 3});
        assert_eq!(
            CpuPlan::new(&manual, 4, 4, true, 8).encoder_threads,
            Some(1)
        );
        assert!(!CpuPlan::new(&serde_json::json!({"encoderThreads": 1}), 4, 4, true, 8).parallel);
        assert!(!CpuPlan::new(&auto, 4, 4, true, 1).parallel);
    }

    #[cfg(windows)]
    #[test]
    fn parallel_candidates_share_staging_and_clean_up_on_error_or_cancellation() {
        use std::{fs, sync::mpsc, time::Duration};
        let root = std::env::temp_dir().join(format!("compare-thread-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("input.png");
        fs::write(&source, b"source").unwrap();
        let journal = root.join("journal");
        let target = root.join("output.jxl");
        let checkpoint = crate::checkpoint::QueueCheckpoint::new(root.join("queue.json"));
        for mode in ["success", "cancel", "failed lossy", "failed exact"] {
            let batch = crate::batch_staging::Batch::default();
            let workspace = batch.scratch(&source).unwrap();
            let cancel = AtomicBool::new(false);
            let mut choice = Comparison {
                plan: ComparisonPlan {
                    base: &target,
                    target: &target,
                    checkpoint: &checkpoint,
                    id: "pair",
                    rename_new: false,
                },
                sizes: None,
                occupied: false,
                threshold_percent: 1,
                parallel: true,
            };
            let cancel_ref = &cancel;
            let (ready_tx, ready_rx) = mpsc::channel();
            let (ack_tx, ack_rx) = mpsc::channel();
            let stage = |length| {
                let output = crate::batch_staging::create_jxl(&root, &journal)?;
                assert_eq!(output.path().parent(), Some(workspace.as_path()));
                output.write_bounded(&vec![1; length], 1024, &cancel)?;
                let verified = output.capture_after_encoding(&cancel)?;
                Ok((output, verified))
            };
            let result = batch.prepare(source.clone(), Some(journal.clone()), || {
                choice.encode(
                    || {
                        ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                        let first = if mode == "failed lossy" {
                            Err(io::Error::other(mode))
                        } else {
                            stage(100)
                        };
                        ack_tx.send(()).unwrap();
                        first
                    },
                    move || {
                        ready_tx.send(()).unwrap();
                        ack_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                        if mode == "failed exact" {
                            return Err(io::Error::other(mode));
                        }
                        let result = stage(101);
                        if mode == "cancel" {
                            cancel_ref.store(true, Ordering::Release);
                        }
                        result
                    },
                    &target,
                    &cancel,
                )
            });
            if mode == "success" {
                let Winner::Lossless(candidate) = result.unwrap() else {
                    panic!("1% boundary must select lossless")
                };
                candidate.discard_candidate().unwrap();
            } else {
                assert!(result.is_err(), "{mode}");
            }
            assert!(batch.finish().is_none());
            assert!(!workspace.exists());
            assert!(!target.exists());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn equal_bytes_favor_lossless_and_only_the_loser_is_discarded() {
        for (near_bytes, lossless_bytes) in [(13, 13), (12, 13), (14, 13)] {
            let target = std::env::temp_dir().join("shared.jxl");
            let checkpoint = crate::checkpoint::QueueCheckpoint::new(target.with_extension("json"));
            let mut comparison = Comparison {
                plan: ComparisonPlan {
                    base: &target,
                    target: &target,
                    checkpoint: &checkpoint,
                    id: "candidate",
                    rename_new: false,
                },
                threshold_percent: 0,
                parallel: false,
                sizes: None,
                occupied: false,
            };
            let near = Cell::new(false);
            let exact = Cell::new(false);
            let winner = comparison
                .choose(
                    Stage(near_bytes, &near),
                    || Ok(Stage(lossless_bytes, &exact)),
                    &AtomicBool::new(false),
                )
                .unwrap();
            assert_eq!(
                matches!(winner, Winner::Lossless(_)),
                lossless_bytes <= near_bytes
            );
            assert_eq!(near.get(), lossless_bytes <= near_bytes);
            assert_eq!(exact.get(), lossless_bytes > near_bytes);
        }
    }

    #[test]
    fn cancellation_or_failed_second_verification_does_not_publish_the_first_stage() {
        let target = std::env::temp_dir().join("shared.jxl");
        let checkpoint = crate::checkpoint::QueueCheckpoint::new(target.with_extension("json"));
        for mode in ["cancel before", "cancel during", "failed verification"] {
            let mut comparison = Comparison {
                plan: ComparisonPlan {
                    base: &target,
                    target: &target,
                    checkpoint: &checkpoint,
                    id: "candidate",
                    rename_new: false,
                },
                threshold_percent: 0,
                parallel: false,
                sizes: None,
                occupied: false,
            };
            let cancel = AtomicBool::new(mode == "cancel before");
            let near = Cell::new(false);
            let exact = Cell::new(false);
            let result = comparison.choose(
                Stage(13, &near),
                || {
                    assert_ne!(mode, "cancel before");
                    if mode == "failed verification" {
                        return Err(io::Error::other("Unverified"));
                    }
                    cancel.store(true, Ordering::Release);
                    Ok(Stage(12, &exact))
                },
                &cancel,
            );
            assert!(result.is_err());
            assert!(near.get());
            assert_eq!(exact.get(), mode == "cancel during");
        }
    }
}
