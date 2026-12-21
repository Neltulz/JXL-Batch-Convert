use super::*;
use crate::{
    drop_intake::DropState, output_transaction::StagedOutput, pixel_conversion::ConvertedStage,
    source_identity::SourceSnapshot, thumbnail_commands::ThumbnailState,
};
use std::{
    fs,
    os::windows::fs::OpenOptionsExt,
    sync::{mpsc, Arc},
};

thread_local! {
    static MOVE_ERRORS: std::cell::RefCell<std::collections::VecDeque<io::Error>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

pub(super) fn before_move() -> io::Result<()> {
    MOVE_ERRORS.with_borrow_mut(|errors| errors.pop_front().map_or(Ok(()), Err))
}

struct Fixture {
    root: PathBuf,
    catalog: Arc<DropState>,
    coordinator: Arc<BatchCoordinator>,
    cancel: Arc<AtomicBool>,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("jxl-queue-{}", uuid::Uuid::new_v4()));
        assert!(crate::recovered_registry::prepare_new_profile(&root).unwrap());
        Self {
            root,
            catalog: Arc::default(),
            coordinator: Arc::default(),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    fn job(&self, name: &str, protected: bool) -> Job {
        let source = self.root.join(format!("{name}.png"));
        fs::write(&source, name).unwrap();
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&[source.clone()], &[]),
            &self.catalog,
        )
        .unwrap();
        let file_id = serde_json::to_value(intake).unwrap()["files"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let stage = StagedOutput::create(&self.root, &self.root.join("journal")).unwrap();
        stage
            .write_bounded(b"published fixture", 64, &self.cancel)
            .unwrap();
        let output = stage.capture_after_encoding(&self.cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &self.cancel).unwrap();
        let receipt = crate::output_commit::commit_png(
            ConvertedStage::fixture(stage, output, source.clone(), snapshot),
            &source,
            &self.root.join(format!("{name}.jxl")),
            &self.cancel,
        )
        .unwrap();
        let destination = self.root.join("Originals").join(format!("{name}.png"));
        if protected {
            Job::Protected {
                file_id,
                receipt,
                destination,
            }
        } else {
            Job::Verified(DeferredOriginalAction {
                delete: false,
                file_id,
                receipt: crate::jpeg_batch::JpegReceipt::fixture(receipt).into(),
                destination,
                enabled: true,
                keep_if_not_smaller: false,
            })
        }
    }

    fn start(
        &self,
        jobs: Vec<Job>,
        delays: &'static [u64],
    ) -> (u64, mpsc::Receiver<(String, Outcome)>) {
        self.start_with_errors(jobs, delays, Vec::new())
    }

    fn start_with_errors(
        &self,
        jobs: Vec<Job>,
        delays: &'static [u64],
        errors: Vec<io::Error>,
    ) -> (u64, mpsc::Receiver<(String, Outcome)>) {
        let worker = self.coordinator.clone();
        let root = self.root.join("journal");
        let runtime = MoveRuntime::from_parts(
            worker.clone(),
            self.catalog.clone(),
            ThumbnailState::default(),
            root.clone(),
        );
        let cancel = self.cancel.clone();
        let (send, receive) = mpsc::channel();
        let batch = self
            .coordinator
            .start_action_for_test(move || {
                let (notice, _rx) = mpsc::channel();
                MOVE_ERRORS.set(errors.into());
                Queue {
                    coordinator: &worker,
                    runtime: &runtime,
                    root: &root,
                    cancel: &cancel,
                    notice: &notice,
                    report: &mut |id, outcome| send.send((id.to_owned(), outcome)).unwrap(),
                }
                .run(jobs, delays)
            })
            .unwrap();
        (batch, receive)
    }
}

fn lock(path: &Path, share: u32) -> fs::File {
    fs::OpenOptions::new()
        .read(true)
        .share_mode(share)
        .open(path)
        .unwrap()
}

#[test]
#[ignore = "requires an explicitly supplied disposable Dropbox folder"]
fn dropbox_locked_original_does_not_delay_other_moves() {
    let id = uuid::Uuid::new_v4();
    let cloud = PathBuf::from(std::env::var_os("JXL_DROPBOX_TEST_ROOT").unwrap())
        .join(format!("jxl-queue-{id}"));
    let state = std::env::temp_dir().join(format!("jxl-queue-state-{id}"));
    fs::create_dir(&cloud).unwrap();
    eprintln!("Disposable move fixtures: {cloud:?}, state: {state:?}");
    assert!(crate::recovered_registry::prepare_new_profile(&state).unwrap());
    let blocked = ["locked-1", "locked-2", "locked-3"];
    let ready = ["ready-1", "ready-2", "ready-3"];
    let names = || blocked.into_iter().chain(ready);
    for name in names() {
        fs::write(cloud.join(format!("{name}.png")), name).unwrap();
    }
    std::thread::sleep(Duration::from_secs(6));
    let cancel = Arc::new(AtomicBool::new(false));
    let catalog = Arc::new(DropState::default());
    let coordinator = Arc::new(BatchCoordinator::default());
    let journal = state.join("journal");
    let mut jobs = Vec::new();
    for name in names() {
        let source = cloud.join(format!("{name}.png"));
        let file = crate::drop_intake::build_result(
            crate::catalog::discover(&[source.clone()], &[]),
            &catalog,
        )
        .unwrap();
        let file_id = serde_json::to_value(file).unwrap()["files"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let drive_stage = crate::output_transaction::DriveStageBatch::create(&source).unwrap();
        let stage = drive_stage.create_stage(&cloud, &journal).unwrap();
        stage
            .write_bounded(format!("output-{name}").as_bytes(), 64, &cancel)
            .unwrap();
        let output = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = crate::output_commit::commit_png(
            ConvertedStage::fixture(stage, output, source.clone(), snapshot),
            &source,
            &cloud.join(format!("{name}.jxl")),
            &cancel,
        )
        .unwrap();
        drop(drive_stage);
        jobs.push(Job::Protected {
            file_id,
            receipt,
            destination: cloud.join("Originals").join(format!("{name}.png")),
        });
    }
    let locked = blocked.map(|name| lock(&cloud.join(format!("{name}.png")), 0));
    let worker = coordinator.clone();
    let runtime = MoveRuntime::from_parts(
        worker.clone(),
        catalog.clone(),
        ThumbnailState::default(),
        journal.clone(),
    );
    let worker_cancel = cancel.clone();
    let (send, results) = mpsc::channel();
    let batch = coordinator
        .start_action_for_test(move || {
            let (notice, _rx) = mpsc::channel();
            Queue {
                coordinator: &worker,
                runtime: &runtime,
                root: &journal,
                cancel: &worker_cancel,
                notice: &notice,
                report: &mut |file, outcome| send.send((file.to_owned(), outcome)).unwrap(),
            }
            .run(jobs, BACKOFF_MS)
        })
        .unwrap();
    let originals = cloud.join("Originals");
    let assert_moved = |name: &str| {
        assert!(!cloud.join(format!("{name}.png")).try_exists().unwrap());
        assert_eq!(
            fs::read(originals.join(format!("{name}.png"))).unwrap(),
            name.as_bytes()
        );
    };
    for _ in ready {
        let (_, outcome) = results.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(outcome, Outcome::Moved));
    }
    for name in ready {
        assert_moved(name);
    }
    for name in blocked {
        assert!(cloud.join(format!("{name}.png")).try_exists().unwrap());
        assert!(!originals.join(format!("{name}.png")).try_exists().unwrap());
    }
    // Outlast the old ten-second limit with all three locks still held.
    assert!(matches!(
        results.recv_timeout(Duration::from_secs(11)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    drop(locked);
    coordinator.drain(batch).unwrap();
    let rest: Vec<_> = results.into_iter().collect();
    assert_eq!(rest.len(), blocked.len());
    assert!(rest
        .iter()
        .all(|(_, outcome)| matches!(outcome, Outcome::Moved)));
    for name in names() {
        assert_moved(name);
        assert_eq!(
            fs::read(cloud.join(format!("{name}.jxl"))).unwrap(),
            format!("output-{name}").as_bytes()
        );
    }
    drop(coordinator);
    drop(catalog);
    let mut wait = crate::original_move_transaction::LockWait::default();
    for name in names() {
        for path in [
            originals.join(format!("{name}.png")),
            cloud.join(format!("{name}.jxl")),
        ] {
            wait.retry(&cancel, || fs::remove_file(&path)).unwrap();
        }
    }
    wait.retry(&cancel, || fs::remove_dir(&originals)).unwrap();
    wait.retry(&cancel, || fs::remove_dir(&cloud)).unwrap();
    wait.retry(&cancel, || fs::remove_dir_all(&state)).unwrap();
}

#[test]
#[ignore = "requires an explicitly supplied disposable Dropbox folder"]
fn dropbox_background_move_survives_a_long_lock() {
    use crate::original_auto_move::background::{Update, Worker};
    let id = uuid::Uuid::new_v4();
    let cloud = PathBuf::from(std::env::var_os("JXL_DROPBOX_TEST_ROOT").unwrap())
        .join(format!("jxl-background-{id}"));
    let state = std::env::temp_dir().join(format!("jxl-background-state-{id}"));
    fs::create_dir(&cloud).unwrap();
    assert!(crate::recovered_registry::prepare_new_profile(&state).unwrap());
    let source = cloud.join("input.png");
    let output = cloud.join("output.jxl");
    let destination = cloud.join("Originals").join("input.png");
    fs::write(&source, b"disposable source").unwrap();
    std::thread::sleep(Duration::from_secs(6));
    let cancel = Arc::new(AtomicBool::new(false));
    let catalog = Arc::new(DropState::default());
    let coordinator = Arc::new(BatchCoordinator::default());
    let journal = state.join("journal");
    let intake = crate::drop_intake::build_result(
        crate::catalog::discover(&[source.clone()], &[]), &catalog,
    ).unwrap();
    let file_id = serde_json::to_value(intake).unwrap()["files"][0]["id"].as_str().unwrap().to_owned();
    let stage_root = crate::output_transaction::DriveStageBatch::create(&source).unwrap();
    let stage = stage_root.create_stage(&cloud, &journal).unwrap();
    stage.write_bounded(b"disposable output", 64, &cancel).unwrap();
    let encoded = stage.capture_after_encoding(&cancel).unwrap();
    let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
    let receipt = crate::output_commit::commit_png(
        ConvertedStage::fixture(stage, encoded, source.clone(), snapshot), &source, &output, &cancel,
    ).unwrap();
    drop(stage_root);
    let locked = lock(&source, 0);
    let worker = coordinator.clone();
    let runtime = MoveRuntime::from_parts(worker.clone(), catalog.clone(), ThumbnailState::default(), journal.clone());
    let worker_cancel = cancel.clone();
    let (send, results) = mpsc::channel();
    let job = Job::Protected { file_id: file_id.clone(), receipt, destination: destination.clone() };
    let batch = coordinator.start_action_for_test(move || {
        let (notice, _rx) = mpsc::channel();
        Queue { coordinator: &worker, runtime: &runtime, root: &journal, cancel: &worker_cancel,
            notice: &notice, report: &mut |file, outcome| send.send((file.to_owned(), outcome)).unwrap(),
        }.run(vec![job], &[])
    }).unwrap();
    coordinator.drain(batch).unwrap();
    assert!(matches!(results.recv().unwrap().1, Outcome::Review(message) if message.contains("Background retries")));
    assert!(coordinator.background.finish_batch(batch, true));
    let worker = coordinator.clone();
    let runtime = MoveRuntime::from_parts(worker.clone(), catalog.clone(), ThumbnailState::default(), state.join("journal"));
    let journal = state.join("journal");
    let (send, updates) = mpsc::channel();
    let background = std::thread::spawn(move || {
        worker.background.run(Worker { coordinator: &worker, runtime: &runtime, journal: &journal,
            decoder: Path::new("unused") }, || true, |_, update| send.send(update).unwrap());
    });
    for seconds in [30, 60, 120, 300, 600, 600, 600, 600, 600, 600, 600, 600] {
        coordinator.background.expedite();
        assert_eq!(coordinator.background.wait_for_retry(&file_id), Duration::from_secs(seconds));
        assert!(matches!(updates.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }
    assert!(source.exists());
    drop(locked);
    coordinator.background.expedite();
    assert!(matches!(updates.recv_timeout(Duration::from_secs(35)).unwrap(), Update::Notice(MoveNotice::Moved { .. })));
    assert!(matches!(updates.recv_timeout(Duration::from_secs(2)).unwrap(), Update::Result(review) if review.status == "moved"));
    background.join().unwrap();
    assert!(!source.exists());
    assert_eq!(fs::read(&destination).unwrap(), b"disposable source");
    assert_eq!(fs::read(&output).unwrap(), b"disposable output");
    drop(coordinator);
    drop(catalog);
    for path in [&cloud, &state] {
        crate::original_move_transaction::LockWait::default()
            .retry(&cancel, || fs::remove_dir_all(path)).unwrap();
    }
}

#[test]
fn mixed_moves_progress_while_verified_and_protected_files_stay_locked() {
    let f = Fixture::new();
    let verified = f.job("verified", false);
    let protected = f.job("protected", true);
    let collision = f.job("collision", true);
    let ready = f.job("ready", false);
    let ready_id = ready.id().to_owned();
    let collision_id = collision.id().to_owned();
    let dir = f.root.join("Originals");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("collision.png"), b"occupied").unwrap();
    // Read sharing permits eligibility checks but denies DELETE at rename preflight.
    let source = lock(verified.receipt().source_path(), 1);
    let output = lock(&protected.receipt().destination, 0);
    let (batch, results) = f.start(vec![verified, protected, collision, ready], BACKOFF_MS);
    let (id, outcome) = results.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(id, collision_id);
    assert!(matches!(outcome, Outcome::Review(_)));
    let (id, outcome) = results.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(id, ready_id);
    assert!(matches!(outcome, Outcome::Moved));
    // Outlast the first retry. Both locks are still held while the other
    // files finish and neither blocked item has emitted a premature failure.
    assert!(matches!(
        results.recv_timeout(Duration::from_millis(400)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    drop((source, output));
    f.coordinator.drain(batch).unwrap();
    let remaining: Vec<_> = results.into_iter().collect();
    assert_eq!(remaining.len(), 2);
    assert!(remaining
        .iter()
        .all(|(_, outcome)| matches!(outcome, Outcome::Moved)));
    for name in ["ready", "verified", "protected"] {
        assert_eq!(
            fs::read(dir.join(format!("{name}.png"))).unwrap(),
            name.as_bytes()
        );
        assert!(!f.root.join(format!("{name}.png")).exists());
        assert_eq!(
            fs::read(f.root.join(format!("{name}.jxl"))).unwrap(),
            b"published fixture"
        );
    }
    assert_eq!(fs::read(dir.join("collision.png")).unwrap(), b"occupied");
    assert_eq!(
        fs::read(f.root.join("collision.png")).unwrap(),
        b"collision"
    );
    let reviews = f.coordinator.review_receipts().retry_entries().unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].file_id, collision_id);
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
#[ignore = "requires Windows file ACL support and icacls on the temporary volume"]
fn real_access_denial_clears_between_automatic_move_rounds() {
    // Only change the explicit read-data permission on this new fixture file.
    // Denying DELETE alone can be overridden by DELETE_CHILD on its parent.
    struct DeniedRead(PathBuf);
    impl DeniedRead {
        fn change(&self, args: &[&str]) -> bool {
            std::process::Command::new("icacls.exe")
                .arg(&self.0)
                .args(args)
                .output()
                .is_ok_and(|output| output.status.success())
        }
    }
    impl Drop for DeniedRead {
        fn drop(&mut self) {
            let restored = self.change(&["/remove:d", "*S-1-1-0"]);
            if !std::thread::panicking() {
                assert!(restored, "could not restore fixture read access");
            }
        }
    }

    let f = Fixture::new();
    let blocked = f.job("blocked", true);
    let ready = f.job("ready", true);
    let ready_id = ready.id().to_owned();
    let blocked_id = blocked.id().to_owned();
    let mut denied = Some(DeniedRead(blocked.receipt().source_path().to_owned()));
    assert!(denied.as_ref().unwrap().change(&["/deny", "*S-1-1-0:(RD)"]));
    let worker = f.coordinator.clone();
    let root = f.root.join("journal");
    let runtime = MoveRuntime::from_parts(
        worker.clone(),
        f.catalog.clone(),
        ThumbnailState::default(),
        root.clone(),
    );
    let cancel = f.cancel.clone();
    let (send, results) = mpsc::channel();
    let batch = f.coordinator.start_action_for_test(move || {
        let (notice, _rx) = mpsc::channel();
        Queue {
            coordinator: &worker,
            runtime: &runtime,
            root: &root,
            cancel: &cancel,
            notice: &notice,
            report: &mut |id, outcome| {
                // This callback runs synchronously before the next retry round.
                if id == ready_id {
                    let file = denied.take().unwrap();
                    assert_eq!(fs::File::open(&file.0).unwrap_err().raw_os_error(), Some(5));
                    drop(file);
                }
                send.send((id.to_owned(), outcome)).unwrap();
            },
        }
        .run(vec![blocked, ready], &[1])
    }).unwrap();
    f.coordinator.drain(batch).unwrap();
    let (first, outcome) = results.recv().unwrap();
    assert_ne!(first, blocked_id);
    assert!(matches!(outcome, Outcome::Moved));
    let (second, outcome) = results.recv().unwrap();
    assert_eq!(second, blocked_id);
    assert!(matches!(outcome, Outcome::Moved));
    assert!(results.recv().is_err());
    assert!(!f.root.join("blocked.png").exists());
    assert_eq!(fs::read(f.root.join("Originals/blocked.png")).unwrap(), b"blocked");
    assert_eq!(fs::read(f.root.join("blocked.jxl")).unwrap(), b"published fixture");
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
fn native_access_denial_can_clear_before_the_next_move_attempt() {
    let f = Fixture::new();
    let job = f.job("brief", false);
    let (batch, results) =
        f.start_with_errors(vec![job], &[1], vec![io::Error::from_raw_os_error(5)]);
    f.coordinator.drain(batch).unwrap();
    assert!(matches!(results.recv().unwrap().1, Outcome::Moved));
    assert!(results.recv().is_err());
    assert_eq!(fs::read(f.root.join("Originals/brief.png")).unwrap(), b"brief");
    assert!(!f.root.join("brief.png").exists());
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
fn persistent_native_access_denial_leaves_only_manual_retry() {
    let f = Fixture::new();
    let job = f.job("denied", true);
    let id = job.id().to_owned();
    let errors = (0..3).map(|_| io::Error::from_raw_os_error(5)).collect();
    let (batch, results) = f.start_with_errors(vec![job], &[1, 1], errors);
    f.coordinator.drain(batch).unwrap();
    assert!(matches!(results.recv().unwrap().1, Outcome::Review(message)
        if message.contains("Access denied after automatic retries") && message.contains("os error 5")));
    assert!(results.recv().is_err());
    assert!(!f.coordinator.background.finish_batch(batch, true));
    assert!(f.coordinator.review_receipts().get_retry(&id).is_ok());
    assert_eq!(fs::read(f.root.join("denied.png")).unwrap(), b"denied");
    assert!(!f.root.join("Originals/denied.png").exists());
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
fn policy_access_denial_is_terminal_even_when_another_attempt_would_succeed() {
    let f = Fixture::new();
    let job = f.job("policy", false);
    let errors = vec![io::Error::new(io::ErrorKind::PermissionDenied, "policy denied")];
    let (batch, results) = f.start_with_errors(vec![job], &[1], errors);
    f.coordinator.drain(batch).unwrap();
    assert!(matches!(results.recv().unwrap().1, Outcome::Review(message) if message == "policy denied"));
    assert!(!f.coordinator.background.finish_batch(batch, true));
    assert!(f.root.join("policy.png").exists());
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
fn exhausted_lock_is_reported_once_and_restart_only_offers_manual_move() {
    let f = Fixture::new();
    let job = f.job("locked", true);
    let hold = lock(job.receipt().source_path(), 0);
    let (batch, results) = f.start(vec![job], &[1, 1]);
    f.coordinator.drain(batch).unwrap();
    drop(hold);
    assert!(
        matches!(results.recv().unwrap().1, Outcome::Review(message) if message.contains("Still locked"))
    );
    assert!(results.recv().is_err());
    let rows = original_retry_store::list(
        &f.root.join("journal"),
        Path::new("unused"),
        &Default::default(),
    )
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].retry_action, Some("move"));
    assert!(f.root.join("locked.png").exists());
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
fn cancellation_during_backoff_leaves_only_inert_plans() {
    let f = Fixture::new();
    let job = f.job("blocked", false);
    let ready = f.job("ready", true);
    let hold = lock(job.receipt().source_path(), 0);
    let (batch, results) = f.start(vec![job, ready], &[12000]);
    assert!(matches!(
        results.recv_timeout(Duration::from_secs(5)).unwrap().1,
        Outcome::Moved
    ));
    f.cancel.store(true, Ordering::Release);
    drop(hold);
    assert!(matches!(
        results.recv_timeout(Duration::from_secs(2)).unwrap().1,
        Outcome::Review(_)
    ));
    f.coordinator.drain(batch).unwrap();
    let rows = original_retry_store::list(
        &f.root.join("journal"),
        Path::new("unused"),
        &Default::default(),
    )
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].retry_action, None);
    assert_eq!(rows[0].retry_storage, Some("interrupted"));
    assert!(f.root.join("blocked.png").exists());
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
fn retry_rechecks_published_output_after_access_returns() {
    let f = Fixture::new();
    let job = f.job("changed", true);
    let ready = f.job("ready", false);
    let hold = lock(job.receipt().source_path(), 0);
    let (batch, results) = f.start(vec![job, ready], &[250, 500]);
    assert!(matches!(
        results.recv_timeout(Duration::from_secs(5)).unwrap().1,
        Outcome::Moved
    ));
    fs::write(f.root.join("changed.jxl"), b"unexpected replacement").unwrap();
    drop(hold);
    f.coordinator.drain(batch).unwrap();
    assert!(
        matches!(results.recv().unwrap().1, Outcome::Review(message) if message.contains("Output identity changed"))
    );
    assert!(f.root.join("changed.png").exists());
    assert!(!f.root.join("Originals/changed.png").exists());
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
fn delete_cannot_enter_move_retry_rounds_even_on_a_sharing_violation() {
    let f = Fixture::new();
    let Job::Verified(mut job) = f.job("retained", false) else {
        unreachable!()
    };
    job.delete = true;
    let hold = lock(job.receipt.commit().source_path(), 0);
    let (batch, results) = f.start(vec![Job::Verified(job)], &[12000]);
    let (_, result) = results.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(matches!(result, Outcome::Review(_)));
    drop(hold);
    f.coordinator.drain(batch).unwrap();
    assert!(results.recv().is_err());
    assert_eq!(fs::read(f.root.join("retained.png")).unwrap(), b"retained");
    fs::remove_dir_all(f.root).unwrap();
}

impl Fixture {
    fn background(
        &self,
        send: mpsc::Sender<crate::original_auto_move::background::Update>,
    ) -> std::thread::JoinHandle<()> {
        let coordinator = self.coordinator.clone();
        let journal = self.root.join("journal");
        let runtime = MoveRuntime::from_parts(
            coordinator.clone(),
            self.catalog.clone(),
            ThumbnailState::default(),
            journal.clone(),
        );
        std::thread::spawn(move || {
            coordinator.background.run(
                crate::original_auto_move::background::Worker {
                    coordinator: &coordinator,
                    runtime: &runtime,
                    journal: &journal,
                    decoder: Path::new("unused"),
                },
                || true,
                |_, update| send.send(update).unwrap(),
            );
        })
    }
}

#[test]
fn background_reports_unverifiable_pending_record_but_respects_consumed_record() {
    use crate::original_auto_move::background::Update;
    for consumed in [false, true] {
        let f = Fixture::new();
        let job = f.job("evidence", false);
        let key = original_retry_store::id(job.receipt()).unwrap().to_owned();
        let hold = lock(job.receipt().source_path(), 0);
        let (batch, results) = f.start(vec![job], &[]);
        f.coordinator.drain(batch).unwrap();
        assert!(matches!(results.recv().unwrap().1, Outcome::Review(_)));
        drop(hold);
        let record = f.root.join("journal/original-retries").join(format!("{key}.retry"));
        if consumed {
            fs::rename(&record, record.with_extension("complete")).unwrap();
        } else {
            fs::write(record, []).unwrap();
        }
        assert!(f.coordinator.background.finish_batch(batch, true));
        f.coordinator.background.expedite();
        let (send, receive) = mpsc::channel();
        f.background(send).join().unwrap();
        if !consumed {
            assert!(matches!(
                receive.recv().unwrap(),
                Update::Result(review) if review.message.contains("verification record")
                    && review.retry_action.is_none()
            ));
        }
        assert!(receive.recv().is_err());
        assert!(f.root.join("evidence.png").exists());
        assert!(!f.root.join("Originals/evidence.png").exists());
        fs::remove_dir_all(f.root).unwrap();
    }
}

#[test]
fn background_retries_past_ten_locks_until_release_or_clear() {
    use crate::original_auto_move::background::Update;
    for clear in [false, true] {
        let f = Fixture::new();
        let job = f.job("long-lock", false);
        let hold = lock(job.receipt().source_path(), 0);
        let (batch, results) = f.start(vec![job], &[]);
        f.coordinator.drain(batch).unwrap();
        let (id, outcome) = results.recv().unwrap();
        assert!(matches!(outcome, Outcome::Review(message) if message.contains("Background retries")));
        let moves = &f.coordinator.background;
        assert!(moves.finish_batch(batch, true));
        let (send, receive) = mpsc::channel();
        let worker = f.background(send);
        for seconds in [30, 60, 120, 300, 600, 600, 600, 600, 600, 600, 600, 600] {
            moves.expedite();
            assert_eq!(moves.wait_for_retry(&id), Duration::from_secs(seconds));
            assert!(matches!(receive.try_recv(), Err(mpsc::TryRecvError::Empty)));
        }
        if clear {
            moves.cancel(None).unwrap();
        }
        drop(hold);
        if !clear {
            moves.expedite();
            assert!(matches!(
                receive.recv_timeout(Duration::from_secs(5)).unwrap(),
                Update::Notice(MoveNotice::Moved { .. })
            ));
            assert!(matches!(
                receive.recv_timeout(Duration::from_secs(5)).unwrap(),
                Update::Result(review) if review.status == "moved"
            ));
        }
        assert!(matches!(
            receive.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        worker.join().unwrap();
        assert_eq!(f.root.join("long-lock.png").exists(), clear);
        assert_eq!(f.root.join("Originals/long-lock.png").exists(), !clear);
        assert_eq!(fs::read(f.root.join("long-lock.jxl")).unwrap(), b"published fixture");
        fs::remove_dir_all(f.root).unwrap();
    }
}

#[test]
fn background_outlasts_full_lock_window_and_yields_to_next_batch() {
    use crate::original_auto_move::background::Update;
    let f = Fixture::new();
    let job = f.job("delayed", false);
    let hold = lock(job.receipt().source_path(), 1);
    let started = Instant::now();
    let (batch, results) = f.start(vec![job], BACKOFF_MS);
    f.coordinator.drain(batch).unwrap();
    assert!(started.elapsed() >= Duration::from_millis(BACKOFF_MS.iter().sum()));
    assert!(
        matches!(results.recv().unwrap().1, Outcome::Review(message) if message.contains("Background retries"))
    );
    assert!(f.coordinator.background.finish_batch(batch, true));
    let (send, receive) = mpsc::channel();
    let worker = f.background(send);
    let lease = crate::admission_lease::acquire(&f.root).unwrap();
    let next = f.coordinator.start_empty_for_test().unwrap();
    f.coordinator.drain(next).unwrap();
    drop(hold);
    // Even with the source unlocked, the other batch's admission lease wins.
    assert!(matches!(
        receive.recv_timeout(Duration::from_secs(16)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    assert!(f.root.join("delayed.png").exists());
    drop(lease);
    assert!(matches!(
        receive.recv_timeout(Duration::from_secs(10)).unwrap(),
        Update::Notice(MoveNotice::Moved { .. })
    ));
    assert!(
        matches!(receive.recv_timeout(Duration::from_secs(2)).unwrap(), Update::Result(review) if review.status == "moved")
    );
    worker.join().unwrap();
    assert_eq!(
        fs::read(f.root.join("Originals/delayed.png")).unwrap(),
        b"delayed"
    );
    assert_eq!(
        fs::read(f.root.join("delayed.jxl")).unwrap(),
        b"published fixture"
    );
    assert!(original_retry_store::list(
        &f.root.join("journal"),
        Path::new("unused"),
        &Default::default()
    )
    .unwrap()
    .is_empty());
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
fn background_cancel_selected_then_clear_wakes_worker_and_restart_is_inert() {
    let f = Fixture::new();
    let a = f.job("cancel", true);
    let id = a.id().to_string();
    let b = f.job("clear", false);
    let holds = (
        lock(a.receipt().source_path(), 0),
        lock(b.receipt().source_path(), 0),
    );
    let (batch, _results) = f.start(vec![a, b], &[]);
    f.coordinator.drain(batch).unwrap();
    assert!(f.coordinator.background.finish_batch(batch, true));
    f.coordinator.background.cancel(Some(&[id])).unwrap();
    let (send, receive) = mpsc::channel();
    let worker = f.background(send);
    f.coordinator.background.cancel(None).unwrap();
    drop(holds);
    assert!(matches!(
        receive.recv_timeout(Duration::from_secs(2)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    worker.join().unwrap();
    let fresh = BatchCoordinator::default();
    let reviews = original_retry_store::list(
        &f.root.join("journal"),
        Path::new("unused"),
        &fresh.review_receipts(),
    )
    .unwrap();
    assert_eq!(reviews.len(), 2);
    assert!(!fresh.background.finish_batch(batch, true));
    for name in ["cancel", "clear"] {
        assert_eq!(
            fs::read(f.root.join(format!("{name}.png"))).unwrap(),
            name.as_bytes()
        );
    }
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
fn background_rechecks_output_and_collision_and_moves_only_remaining_live_item() {
    use crate::original_auto_move::background::Update;
    let f = Fixture::new();
    let jobs: Vec<_> = ["cancelled", "changed", "occupied", "ready"]
        .iter()
        .map(|name| f.job(name, true))
        .collect();
    let id = jobs[0].id().to_owned();
    let holds: Vec<_> = jobs
        .iter()
        .map(|job| lock(job.receipt().source_path(), 0))
        .collect();
    let (batch, _results) = f.start(jobs, &[]);
    f.coordinator.drain(batch).unwrap();
    f.coordinator.background.cancel(Some(&[id])).unwrap();
    drop(holds);
    fs::write(f.root.join("changed.jxl"), b"replacement").unwrap();
    fs::create_dir_all(f.root.join("Originals")).unwrap();
    fs::write(f.root.join("Originals/occupied.png"), b"existing").unwrap();
    assert!(f.coordinator.background.finish_batch(batch, true));
    f.coordinator.background.expedite();
    let (send, receive) = mpsc::channel();
    f.background(send).join().unwrap();
    let updates: Vec<_> = receive
        .into_iter()
        .filter_map(|update| match update {
            Update::Result(review) => Some(review.status),
            _ => None,
        })
        .collect();
    assert_eq!(updates.iter().filter(|v| **v == "moved").count(), 1);
    assert_eq!(updates.iter().filter(|v| **v == "blocked").count(), 2);
    for name in ["cancelled", "changed", "occupied"] {
        assert_eq!(
            fs::read(f.root.join(format!("{name}.png"))).unwrap(),
            name.as_bytes()
        );
    }
    assert_eq!(
        fs::read(f.root.join("Originals/occupied.png")).unwrap(),
        b"existing"
    );
    assert_eq!(
        fs::read(f.root.join("Originals/ready.png")).unwrap(),
        b"ready"
    );
    fs::remove_dir_all(f.root).unwrap();
}

#[test]
fn background_clear_joins_in_flight_delivery_before_returning() {
    use crate::original_auto_move::background::Worker;
    let f = Fixture::new();
    let job = f.job("in-flight", true);
    let hold = lock(job.receipt().source_path(), 0);
    let (batch, _results) = f.start(vec![job], &[]);
    f.coordinator.drain(batch).unwrap();
    drop(hold);
    assert!(f.coordinator.background.finish_batch(batch, true));
    f.coordinator.background.expedite();
    let coordinator = &f.coordinator;
    let journal = f.root.join("journal");
    let runtime = MoveRuntime::from_parts(
        coordinator.clone(),
        f.catalog.clone(),
        ThumbnailState::default(),
        journal.clone(),
    );
    std::thread::scope(|scope| {
        let (entered, wait) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let (done, stopped) = mpsc::channel();
        scope.spawn(move || {
            let mut first = true;
            coordinator.background.run(
                Worker {
                    coordinator,
                    runtime: &runtime,
                    journal: &journal,
                    decoder: Path::new("unused"),
                },
                || true,
                |_, _| {
                    if first {
                        first = false;
                        entered.send(()).unwrap();
                        resume.recv_timeout(Duration::from_secs(5)).unwrap();
                    }
                },
            );
        });
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        scope.spawn(move || {
            coordinator.background.cancel(None).unwrap();
            done.send(()).unwrap();
        });
        assert!(matches!(
            stopped.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        release.send(()).unwrap();
        stopped.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    assert_eq!(
        fs::read(f.root.join("Originals/in-flight.png")).unwrap(),
        b"in-flight"
    );
    fs::remove_dir_all(f.root).unwrap();
}
