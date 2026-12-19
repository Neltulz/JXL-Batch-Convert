//! Share one workspace per source drive across all workers. Recovery journals
//! remain durable outside the workspace, including for specialized decoders.
use crate::output_transaction::StagedOutput;
use std::{io, path::Path};

#[cfg(windows)]
mod windows {
    use super::*;
    use crate::output_transaction::{drive_root, DriveStageBatch};
    use std::{
        cell::RefCell,
        collections::HashMap,
        path::PathBuf,
        sync::{Arc, Mutex},
    };

    #[derive(Clone, Default)]
    pub(crate) struct Batch(Arc<Mutex<HashMap<PathBuf, DriveStageBatch>>>);

    // Only the synchronous prepare poll may create outputs. Never carry a
    // worker-local binding across the phase boundary or into publication.
    thread_local! {
        static CURRENT: RefCell<Option<(Batch, PathBuf, Option<PathBuf>)>> = const { RefCell::new(None) };
    }

    /// Carry the current job's workspace into its scoped second encoder.
    pub(crate) fn inherit<T>(work: impl FnOnce() -> T) -> impl FnOnce() -> T {
        let binding = CURRENT.with(|slot| slot.borrow().clone());
        move || match binding {
            Some((batch, source, journal)) => batch.prepare(source, journal, work),
            None => work(),
        }
    }

    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            CURRENT.with(|slot| slot.take());
        }
    }

    impl Batch {
        /// Drop all batch-owned workspaces after the workers have drained.
        /// A retained directory means cleanup could not be completed safely.
        pub(crate) fn finish(self) -> Option<String> {
            let Ok(shared) = Arc::try_unwrap(self.0) else {
                return Some(
                    "Temporary files could not be cleaned; review the Recovery tab.".into(),
                );
            };
            let Ok(drives) = shared.into_inner() else {
                return Some(
                    "Temporary files could not be cleaned; review the Recovery tab.".into(),
                );
            };
            let mut retained = false;
            for (_, drive) in drives {
                let path = drive.path().to_owned();
                drop(drive);
                if path.exists() {
                    eprintln!(
                        "[JXL] Batch staging directory retained for review: {}",
                        path.display()
                    );
                    retained = true;
                }
            }
            retained
                .then(|| "Temporary files could not be cleaned; review the Recovery tab.".into())
        }

        pub(crate) fn prepare<T>(
            &self,
            source: PathBuf,
            journal: Option<PathBuf>,
            work: impl FnOnce() -> T,
        ) -> T {
            CURRENT.with(|slot| {
                assert!(slot.borrow().is_none(), "Nested conversion preparation");
                slot.replace(Some((self.clone(), source, journal)));
            });
            let _reset = Reset;
            work()
        }
        fn with_drive<T>(
            &self,
            source: &Path,
            work: impl FnOnce(&mut DriveStageBatch) -> io::Result<T>,
        ) -> io::Result<T> {
            let root = drive_root(source)?;
            let mut drives = self
                .0
                .lock()
                .map_err(|_| io::Error::other("Staging unavailable"))?;
            let drive = match drives.entry(root) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(DriveStageBatch::create(source)?)
                }
            };
            work(drive)
        }
        pub(crate) fn scratch(&self, source: &Path) -> io::Result<PathBuf> {
            self.with_drive(source, |drive| Ok(drive.path().to_owned()))
        }
    }

    pub(crate) fn create_jxl(destination: &Path, journal: &Path) -> io::Result<StagedOutput> {
        CURRENT.with(|slot| {
            let binding = slot.borrow();
            let Some((batch, source, durable)) = binding.as_ref() else {
                return StagedOutput::create(destination, journal);
            };
            batch.with_drive(source, |drive| {
                let mut stage =
                    drive.create_stage(destination, durable.as_deref().unwrap_or(journal))?;
                drive.track_jxl(&mut stage);
                Ok(stage)
            })
        })
    }

    pub(crate) fn current_source_drive() -> io::Result<Option<PathBuf>> {
        CURRENT.with(|slot| {
            let binding = slot.borrow();
            binding.as_ref().map(|(_, source, _)| drive_root(source)).transpose()
        })
    }

    fn register(
        work: impl FnOnce(&mut DriveStageBatch, Option<&Path>) -> io::Result<()>,
    ) -> io::Result<()> {
        CURRENT.with(|slot| {
            let binding = slot.borrow();
            let Some((batch, source, journal)) = binding.as_ref() else {
                return Ok(());
            };
            batch.with_drive(source, |drive| work(drive, journal.as_deref()))
        })
    }

    pub(crate) fn track_directory(
        path: &Path,
        directory: &crate::output_commit::journal_io::LockedDirectory,
    ) -> io::Result<()> {
        register(|drive, journal| {
            drive.track_directory(path, directory.identity())?;
            if let Some(journal) = journal {
                drive.persist_directory(journal, path, directory.identity())?;
            }
            Ok(())
        })
    }

    pub(crate) fn track_file(
        path: &Path,
        identity: &crate::source_identity::SourceIdentity,
    ) -> io::Result<()> {
        register(|drive, journal| {
            drive.track_file(path, identity)?;
            if let Some(journal) = journal {
                drive.persist_file(journal, path, identity)?;
            }
            Ok(())
        })
    }

    pub(crate) fn track_mutable_file(
        path: &Path,
        identity: &crate::source_identity::SourceIdentity,
    ) -> io::Result<()> {
        register(|drive, journal| {
            drive.track_mutable_file(path, identity)?;
            if let Some(journal) = journal {
                drive.persist_mutable_file(journal, path, identity)?;
            }
            Ok(())
        })
    }

    pub(crate) fn track_intermediate(
        stage: &StagedOutput,
        verified: &crate::output_transaction::VerifiedStage,
    ) -> io::Result<()> {
        register(|drive, durable| {
            let journal = stage
                .journal_path()
                .parent()
                .ok_or_else(|| io::Error::other("Missing scratch journal"))?;
            drive.track_directory(journal, stage.journal_directory_identity())?;
            drive.track_file(stage.journal_path(), stage.journal_record_identity())?;
            drive.track_file(stage.path(), verified.identity())?;
            if let Some(durable) = durable {
                drive.persist_directory(durable, journal, stage.journal_directory_identity())?;
                drive.persist_file(
                    durable,
                    stage.journal_path(),
                    stage.journal_record_identity(),
                )?;
                drive.persist_file(durable, stage.path(), verified.identity())?;
            }
            Ok(())
        })
    }

    pub(crate) fn track_unfinished_intermediate(stage: &StagedOutput) -> io::Result<()> {
        let identity = stage
            .capture_after_encoding(&std::sync::atomic::AtomicBool::new(false))?
            .identity()
            .clone();
        let journal = stage
            .journal_path()
            .parent()
            .ok_or_else(|| io::Error::other("Missing scratch journal"))?;
        register(|drive, durable| {
            if journal.starts_with(drive.path()) {
                drive.track_directory(journal, stage.journal_directory_identity())?;
                drive.track_file(stage.journal_path(), stage.journal_record_identity())?;
                if let Some(durable) = durable {
                    drive.persist_directory(
                        durable,
                        journal,
                        stage.journal_directory_identity(),
                    )?;
                    drive.persist_file(
                        durable,
                        stage.journal_path(),
                        stage.journal_record_identity(),
                    )?;
                }
            } else {
                // Some intermediate stages use the durable batch journal
                // directly. Remove their own ownership record only after the
                // corresponding intermediate has been removed.
                drive.track_intermediate_record(stage)?;
            }
            drive.track_mutable_file(stage.path(), &identity)?;
            if let Some(durable) = durable {
                drive.persist_mutable_file(durable, stage.path(), &identity)?;
            }
            Ok(())
        })
    }
}

#[cfg(windows)]
pub(crate) use windows::{
    create_jxl, current_source_drive, inherit, track_directory, track_file, track_intermediate, track_mutable_file,
    track_unfinished_intermediate, Batch,
};

#[cfg(not(windows))]
pub(crate) fn create_jxl(destination: &Path, journal: &Path) -> io::Result<StagedOutput> {
    StagedOutput::create(destination, journal)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn tracked_intermediate_and_its_durable_record_are_removed_on_finish() {
        let root =
            std::env::temp_dir().join(format!("jxl-staging-record-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"untouched").unwrap();
        let journal = root.join("journal");
        let batch = Batch::default();
        let workspace = batch.scratch(&source).unwrap();
        let intermediate = workspace.join("decoded.pam");
        batch.prepare(source.clone(), Some(journal.clone()), || {
            fs::write(&intermediate, b"decoded").unwrap();
            let identity = crate::source_identity::SourceSnapshot::capture(
                &intermediate,
                &std::sync::atomic::AtomicBool::new(false),
            )
            .unwrap()
            .identity;
            track_file(&intermediate, &identity).unwrap();
        });
        assert_eq!(fs::read_dir(&journal).unwrap().count(), 1);
        assert!(batch.finish().is_none());
        assert!(!intermediate.exists());
        assert_eq!(fs::read_dir(&journal).unwrap().count(), 0);
        assert_eq!(fs::read(&source).unwrap(), b"untouched");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unfinished_staged_intermediate_is_cleaned_after_partial_write() {
        let root = std::env::temp_dir().join(format!(
            "jxl-unfinished-intermediate-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"untouched").unwrap();
        let journal = root.join("journal");
        let batch = Batch::default();
        let workspace = batch.scratch(&source).unwrap();
        let intermediate_path = batch.prepare(source.clone(), Some(journal.clone()), || {
            let stage = StagedOutput::create(&workspace, &workspace.join("input-journal")).unwrap();
            track_unfinished_intermediate(&stage).unwrap();
            stage
                .write_bounded(b"partial", 1024, &std::sync::atomic::AtomicBool::new(false))
                .unwrap();
            let external_record = StagedOutput::create(&workspace, &journal).unwrap();
            track_unfinished_intermediate(&external_record).unwrap();
            external_record
                .write_bounded(b"partial", 1024, &std::sync::atomic::AtomicBool::new(false))
                .unwrap();
            stage.path().to_owned()
        });
        assert!(batch.finish().is_none());
        assert!(!intermediate_path.exists());
        assert_eq!(fs::read_dir(journal).unwrap().count(), 0);
        assert_eq!(fs::read(source).unwrap(), b"untouched");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finish_reports_a_retained_publication_stage() {
        let root =
            std::env::temp_dir().join(format!("jxl-staging-warning-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"untouched").unwrap();
        let batch = Batch::default();
        let stage = batch
            .prepare(source.clone(), None, || {
                create_jxl(&root, &root.join("journal"))
            })
            .unwrap();
        let stage_path = stage.path().to_owned();
        let batch_dir = stage_path.parent().unwrap().to_owned();
        stage.hand_off_to_recovery();
        drop(stage);
        assert!(batch.finish().is_some());
        assert!(stage_path.exists());
        assert_eq!(fs::read(&source).unwrap(), b"untouched");
        fs::remove_file(stage_path).unwrap();
        fs::remove_dir(&batch_dir).unwrap();
        let _ = fs::remove_dir(batch_dir.parent().unwrap());
        fs::remove_dir_all(root).unwrap();
    }
}
