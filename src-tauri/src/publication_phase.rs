//! A conversion runs synchronously until its one explicit publication point.
//! Keeping its suspended future preserves format-specific typed evidence and
//! borrowed retry callbacks without keeping a worker or resource permit busy.
//! No other asynchronous operations are allowed in these conversion futures.
use std::{
    future::{poll_fn, Future},
    pin::Pin,
    task::{Context, Poll, Waker},
};

pub(super) async fn before_publish() {
    let mut staged = false;
    poll_fn(|cx| {
        if staged {
            Poll::Ready(())
        } else {
            staged = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await
}

pub(super) struct Pending<F>(Pin<Box<F>>);

pub(super) fn prepare<F: Future>(job: F) -> Result<Pending<F>, F::Output> {
    let mut job = Box::pin(job);
    match job.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(early) => Err(early),
        Poll::Pending => Ok(Pending(job)),
    }
}

pub(super) fn publish<F: Future>(mut job: Pending<F>) -> F::Output {
    match job.0.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(outcome) => outcome,
        Poll::Pending => panic!("Conversion yielded twice during publication"),
    }
}

pub(super) fn single<F: Future>(job: F) -> F::Output {
    match prepare(job) {
        Ok(pending) => publish(pending),
        Err(early) => early,
    }
}

use crate::{
    output_transaction::{StagedOutput, VerifiedStage},
    source_identity::{same_verified_output, SourceIdentity, SourceSnapshot},
};
use std::{io, path::PathBuf, sync::atomic::AtomicBool};

/// Keep the ownership record and verified identities between passes, never
/// a source, stage, or ancestor handle. Reopening fails closed on replacement.
pub(crate) struct Detached {
    stage: StagedOutput,
    stage_identity: SourceIdentity,
    source_path: PathBuf,
    source_identity: SourceIdentity,
}

impl Detached {
    pub(crate) fn new(
        stage: StagedOutput,
        verified: VerifiedStage,
        source: SourceSnapshot,
    ) -> Self {
        #[cfg(windows)]
        stage.remember_verified(verified.identity());
        Self {
            stage,
            stage_identity: verified.identity().clone(),
            source_path: source.path().to_owned(),
            source_identity: source.identity,
        }
    }

    pub(crate) async fn resume(
        self,
        cancel: &AtomicBool,
    ) -> io::Result<(StagedOutput, VerifiedStage, SourceSnapshot)> {
        before_publish().await;
        let source = SourceSnapshot::capture(&self.source_path, cancel)?;
        if source.identity != self.source_identity {
            return Err(io::Error::other(
                "Source changed before publication. Original kept.",
            ));
        }
        let verified = self.stage.capture_after_encoding(cancel)?;
        if !same_verified_output(verified.identity(), &self.stage_identity) {
            return Err(io::Error::other(
                "JXL stage changed before publication. Original and stage retained.",
            ));
        }
        #[cfg(windows)]
        let (stage, verified) = self.stage.transfer_for_publication(verified, cancel)?;
        #[cfg(not(windows))]
        let stage = self.stage;
        Ok((stage, verified, source))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{fs, os::windows::fs::OpenOptionsExt};

    #[test]
    fn deferred_outputs_release_handles_and_reject_changes_before_publication() {
        for change in ["source", "stage", "neither"] {
            let root = std::env::temp_dir().join(format!("deferred-jxl-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let cancel = AtomicBool::new(false);
            let source = root.join("source.png");
            fs::write(&source, b"source").unwrap();
            let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
            let output = stage.path().to_owned();
            fs::write(&output, b"verified").unwrap();
            let verified = stage.capture_after_encoding(&cancel).unwrap();
            let detached = Detached::new(
                stage,
                verified,
                SourceSnapshot::capture(&source, &cancel).unwrap(),
            );
            let pending = prepare(detached.resume(&cancel))
                .ok()
                .expect("stage must yield once");
            for path in [&source, &output] {
                drop(
                    fs::OpenOptions::new()
                        .read(true)
                        .share_mode(0)
                        .open(path)
                        .unwrap(),
                );
            }
            match change {
                "source" => fs::write(&source, b"edited").unwrap(),
                "stage" => fs::write(&output, b"tampered").unwrap(),
                _ => (),
            }
            assert_eq!(publish(pending).is_ok(), change == "neither");
            assert!(source.exists() && output.exists());
            fs::remove_dir_all(root).unwrap();
        }
    }
}
