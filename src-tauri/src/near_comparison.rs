//! Choose between verified stages before either reaches the publication barrier.
use crate::{pixel_conversion::PngEncoding, png_batch::ComparisonPlan};
use std::{
    io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub(crate) struct Comparison<'a> {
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

impl Comparison<'_> {
    pub fn won(&self) -> bool {
        self.sizes.is_some_and(|(near, lossless)| lossless <= near)
    }

    pub fn choose<N: Candidate, L: Candidate>(
        &mut self,
        near: N,
        alternative: impl FnOnce() -> io::Result<L>,
        destination: &Path,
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
        self.sizes = Some((near.bytes(), lossless.bytes()));
        if self.won() {
            let prepare = || {
                near.discard_candidate()?;
                check()?;
                if destination != self.plan.target {
                    if !self.plan.rename_new
                        && crate::output_collision::should_skip(self.plan.target)?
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
            Ok(Winner::Lossless(lossless))
        } else {
            if let Err(error) = lossless.discard_candidate().and_then(|_| check()) {
                near.discard_candidate()?;
                return Err(error);
            }
            Ok(Winner::Near(near))
        }
    }
}

pub(crate) fn select<T: Candidate>(
    comparison: Option<&mut Comparison<'_>>,
    destination: &mut std::path::PathBuf,
    cancel: &AtomicBool,
    near: T,
    encode_lossless: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let Some(comparison) = comparison else {
        return Ok(near);
    };
    match comparison.choose(near, encode_lossless, destination, cancel)? {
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
                sizes: None,
                occupied: false,
            };
            let near = Cell::new(false);
            let exact = Cell::new(false);
            let winner = comparison
                .choose(
                    Stage(near_bytes, &near),
                    || Ok(Stage(lossless_bytes, &exact)),
                    &target,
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
                &target,
                &cancel,
            );
            assert!(result.is_err());
            assert!(near.get());
            assert_eq!(exact.get(), mode == "cancel during");
        }
    }
}
