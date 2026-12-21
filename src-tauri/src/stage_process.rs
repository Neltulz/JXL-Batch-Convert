//! Experimental owner-thread process-to-stage runner used by private batch paths.
//! Child output is never given a stage handle. No stage writes occur after return.
use crate::{
    output_transaction::{StageWriter, StagedOutput},
    polled_pipe,
    process_runner::{self, ToolError},
};
use std::{
    ffi::OsString,
    io::{self, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

struct RunningJob {
    job: process_runner::windows_job::Job,
    child: Child,
    stopped: bool,
}
impl RunningJob {
    fn stop(&mut self) -> io::Result<()> {
        let result = self.job.terminate_and_wait();
        if result.is_err() {
            let _ = self.child.kill();
        }
        let waited = self.child.wait();
        if result.is_ok() && waited.is_ok() {
            self.stopped = true;
        }
        result.and(waited.map(|_| ()))
    }
}
impl Drop for RunningJob {
    fn drop(&mut self) {
        if !self.stopped {
            let _ = self.job.terminate_and_wait();
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
struct Sink<'a> {
    writer: &'a mut StageWriter,
    cancel: &'a AtomicBool,
}
impl Write for Sink<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writer.write_chunk(bytes, self.cancel)?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Blocks a backend worker, not the UI. The explicit maximum is enforced
/// before any bytes are written. Every spawned process is put in a kill-on-close
/// Windows job before it resumes; cleanup reports failure if stop/wait fails.
pub fn run_to_stage(
    executable: &Path,
    args: &[OsString],
    stage: &StagedOutput,
    maximum: u64,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<String, ToolError> {
    if cancel.load(Ordering::Acquire) {
        return Err(ToolError::Cancelled);
    }
    let mut writer = stage.begin_stream(maximum, cancel).map_err(ToolError::Io)?;
    let stderr = run_to_sink(
        executable,
        args,
        &mut Sink {
            writer: &mut writer,
            cancel,
        },
        maximum,
        cancel,
        timeout,
    )?;
    writer.finish(cancel).map_err(ToolError::Io)?;
    Ok(stderr)
}

pub(crate) fn run_to_stage_limited(
    executable: &Path,
    args: &[OsString],
    stage: &StagedOutput,
    maximum: u64,
    cancel: &AtomicBool,
    timeout: Duration,
    memory_limit: usize,
) -> Result<String, ToolError> {
    let mut writer = stage.begin_stream(maximum, cancel).map_err(ToolError::Io)?;
    let stderr = run_to_sink_limited(
        executable,
        args,
        &mut Sink {
            writer: &mut writer,
            cancel,
        },
        maximum,
        cancel,
        timeout,
        memory_limit,
    )?;
    writer.finish(cancel).map_err(ToolError::Io)?;
    Ok(stderr)
}

/// Stream bounded binary stdout to an owner-thread sink. The caller must use a
/// synchronous sink with no background writes. Process-tree cleanup remains
/// identical to run_to_stage and no sink writes occur after this returns.
pub fn run_to_sink<W: Write>(
    executable: &Path,
    args: &[OsString],
    sink: &mut W,
    maximum: u64,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<String, ToolError> {
    run_to_sink_with_memory(
        executable,
        args,
        sink,
        maximum,
        cancel,
        timeout,
        None,
        Stdio::null(),
    )
}

pub(crate) fn run_to_sink_limited<W: Write>(
    executable: &Path,
    args: &[OsString],
    sink: &mut W,
    maximum: u64,
    cancel: &AtomicBool,
    timeout: Duration,
    memory_limit: usize,
) -> Result<String, ToolError> {
    run_to_sink_limited_with_input(executable, args, sink, maximum, cancel, timeout, memory_limit, Stdio::null())
}

pub(crate) fn run_to_sink_limited_with_input<W: Write>(
    executable: &Path,
    args: &[OsString],
    sink: &mut W,
    maximum: u64,
    cancel: &AtomicBool,
    timeout: Duration,
    memory_limit: usize,
    input: Stdio,
) -> Result<String, ToolError> {
    if memory_limit == 0 {
        return Err(ToolError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid process memory limit",
        )));
    }
    run_to_sink_with_memory(
        executable,
        args,
        sink,
        maximum,
        cancel,
        timeout,
        Some(memory_limit),
        input,
    )
}

/// Feed the already bounded reference PNG directly to cjxl. Drain stdout
/// concurrently. Dropping the child and job closes the pipe on every exit,
/// including spawn failures, timeout and cancellation, before joining the writer.
pub(crate) fn encode_from_png(
    executable: &Path,
    args: &[OsString],
    png: &[u8],
    stage: &StagedOutput,
    maximum: u64,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<(), ToolError> {
    let mut writer = stage.begin_stream(maximum, cancel).map_err(ToolError::Io)?;
    let (reader, mut input) = io::pipe().map_err(ToolError::Io)?;
    thread::scope(|scope| {
        let sender = thread::Builder::new()
            .spawn_scoped(scope, move || input.write_all(png))
            .map_err(ToolError::Io)?;
        let output = run_to_sink_with_memory(
            executable,
            args,
            &mut Sink {
                writer: &mut writer,
                cancel,
            },
            maximum,
            cancel,
            timeout,
            None,
            Stdio::from(reader),
        );
        let sent = sender
            .join()
            .map_err(|_| ToolError::Io(io::Error::other("PNG input writer stopped")))?;
        output?;
        sent.map_err(ToolError::Io)?;
        writer.finish(cancel).map_err(ToolError::Io)
    })
}

fn run_to_sink_with_memory<W: Write>(
    executable: &Path,
    args: &[OsString],
    sink: &mut W,
    maximum: u64,
    cancel: &AtomicBool,
    timeout: Duration,
    memory_limit: Option<usize>,
    input: Stdio,
) -> Result<String, ToolError> {
    if cancel.load(Ordering::Acquire) {
        return Err(ToolError::Cancelled);
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| ToolError::Io(io::Error::other("Invalid timeout")))?;
    let job = process_runner::windows_job::Job::with_process_memory_limit(memory_limit)
        .map_err(ToolError::Io)?;
    let mut command = Command::new(executable);
    command
        .args(args)
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000 | 0x0000_0004);
    let child = command.spawn().map_err(ToolError::Io)?;
    let mut running = RunningJob {
        job,
        child,
        stopped: false,
    };
    if let Err(error) = running.job.assign_and_resume(&running.child) {
        return Err(ToolError::Io(error));
    }
    let mut stdout = running
        .child
        .stdout
        .take()
        .ok_or_else(|| ToolError::Io(io::Error::other("Missing stdout")))?;
    let stderr = running
        .child
        .stderr
        .take()
        .ok_or_else(|| ToolError::Io(io::Error::other("Missing stderr")))?;
    let (err_tx, err_rx) = mpsc::channel();
    process_runner::read_pipe(stderr, 16_000, err_tx);
    let remaining = deadline.saturating_duration_since(Instant::now());
    let copied = polled_pipe::copy(&mut stdout, sink, cancel, remaining, maximum);
    drop(stdout);
    let status: Result<ExitStatus, ToolError> = match copied {
        Err(error) => Err(match error.kind() {
            io::ErrorKind::Interrupted => ToolError::Cancelled,
            io::ErrorKind::TimedOut => ToolError::TimedOut,
            io::ErrorKind::InvalidData => ToolError::OutputTooLarge,
            _ => ToolError::Io(error),
        }),
        Ok(_) => loop {
            if cancel.load(Ordering::Acquire) {
                break Err(ToolError::Cancelled);
            }
            if Instant::now() >= deadline {
                break Err(ToolError::TimedOut);
            }
            match running.child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => thread::sleep(Duration::from_millis(10)),
                Err(error) => break Err(ToolError::Io(error)),
            }
        },
    };
    running.stop().map_err(ToolError::Io)?;
    let status = status?;
    let (stderr, _) =
        process_runner::receive_pipe(&err_rx, Instant::now() + Duration::from_secs(1))?;
    let stderr = String::from_utf8_lossy(&stderr).into_owned();
    if !status.success() {
        return Err(ToolError::Failed {
            code: status.code(),
            kind: process_runner::classify(&stderr),
            stderr,
        });
    }
    if cancel.load(Ordering::Acquire) {
        return Err(ToolError::Cancelled);
    }
    Ok(stderr)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::Arc};
    fn args(name: &str) -> Vec<OsString> {
        vec![
            "--exact".into(),
            format!("stage_process::tests::{name}").into(),
            "--nocapture".into(),
        ]
    }
    fn root() -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("jxl-stage-process-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        path
    }
    fn in_child() -> bool {
        std::env::args().any(|arg| arg == "--exact")
    }
    #[test]
    fn fixture_success() {
        if in_child() {
            print!("valid output");
        }
    }
    #[test]
    fn fixture_failure() {
        if in_child() {
            eprint!("test tool failure");
            std::process::exit(3);
        }
    }
    #[test]
    fn fixture_large() {
        if in_child() {
            print!("{}", "x".repeat(100_000));
        }
    }
    #[test]
    fn fixture_over_16mib() {
        if in_child() {
            let mut out = std::io::stdout().lock();
            for _ in 0..257 {
                out.write_all(&[b'x'; 64 * 1024]).unwrap();
            }
        }
    }
    #[test]
    fn fixture_sleep() {
        if in_child() {
            thread::sleep(Duration::from_secs(3));
        }
    }
    #[test]
    fn fixture_grandchild() {
        if in_child() {
            thread::sleep(Duration::from_millis(700));
            fs::write(std::env::var_os("JXL_STAGE_TREE_LEAK").unwrap(), b"alive").unwrap();
        }
    }
    #[test]
    fn fixture_descendant() {
        if in_child() {
            let _child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "stage_process::tests::fixture_grandchild",
                    "--nocapture",
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            fs::write(std::env::var_os("JXL_STAGE_TREE_READY").unwrap(), b"ready").unwrap();
            thread::sleep(Duration::from_secs(5));
        }
    }
    #[test]
    fn completes_or_retains_partial_stage_on_error_and_overflow() {
        let root = root();
        let cancel = AtomicBool::new(false);
        let exe = std::env::current_exe().unwrap();
        let good = StagedOutput::create(&root, &root.join("journal")).unwrap();
        run_to_stage(
            &exe,
            &args("fixture_success"),
            &good,
            4096,
            &cancel,
            Duration::from_secs(3),
        )
        .unwrap();
        assert!(fs::read(good.path())
            .unwrap()
            .windows(12)
            .any(|x| x == b"valid output"));
        let failed = StagedOutput::create(&root, &root.join("journal")).unwrap();
        assert!(matches!(
            run_to_stage(
                &exe,
                &args("fixture_failure"),
                &failed,
                4096,
                &cancel,
                Duration::from_secs(3)
            ),
            Err(ToolError::Failed { .. })
        ));
        let overflow = StagedOutput::create(&root, &root.join("journal")).unwrap();
        assert!(matches!(
            run_to_stage(
                &exe,
                &args("fixture_large"),
                &overflow,
                1024,
                &cancel,
                Duration::from_secs(3)
            ),
            Err(ToolError::OutputTooLarge)
        ));
        let partial = fs::read(overflow.path()).unwrap();
        assert!(partial.len() <= 1024);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(fs::read(overflow.path()).unwrap(), partial);
        drop((good, failed, overflow));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn blocked_png_input_writer_joins_on_timeout_and_spawn_failure() {
        let root = root();
        let cancel = AtomicBool::new(false);
        let data = vec![0; 1024 * 1024];
        for missing in [false, true] {
            let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
            let executable = if missing {
                root.join("missing.exe")
            } else {
                std::env::current_exe().unwrap()
            };
            let result = encode_from_png(
                &executable,
                &args("fixture_sleep"),
                &data,
                &stage,
                4096,
                &cancel,
                Duration::from_millis(200),
            );
            if missing {
                assert!(matches!(result, Err(ToolError::Io(_))));
            } else {
                assert!(matches!(result, Err(ToolError::TimedOut)));
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn spawn_failure_and_timeout_preserve_stages_without_late_writes() {
        let root = root();
        let cancel = AtomicBool::new(false);
        let missing = StagedOutput::create(&root, &root.join("journal")).unwrap();
        assert!(matches!(
            run_to_stage(
                &root.join("missing.exe"),
                &[],
                &missing,
                4096,
                &cancel,
                Duration::from_secs(2)
            ),
            Err(ToolError::Io(_))
        ));
        assert_eq!(fs::read(missing.path()).unwrap(), b"");
        let timeout = StagedOutput::create(&root, &root.join("journal")).unwrap();
        assert!(matches!(
            run_to_stage(
                &std::env::current_exe().unwrap(),
                &args("fixture_sleep"),
                &timeout,
                4096,
                &cancel,
                Duration::from_millis(100)
            ),
            Err(ToolError::TimedOut)
        ));
        let bytes = fs::read(timeout.path()).unwrap();
        thread::sleep(Duration::from_millis(150));
        assert_eq!(fs::read(timeout.path()).unwrap(), bytes);
        drop((missing, timeout));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn streams_more_than_legacy_limit_with_explicit_cap() {
        let root = root();
        let cancel = AtomicBool::new(false);
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        run_to_stage(
            &std::env::current_exe().unwrap(),
            &args("fixture_over_16mib"),
            &stage,
            18 * 1024 * 1024,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let size = fs::metadata(stage.path()).unwrap().len();
        assert!(size > 16 * 1024 * 1024 && size <= 18 * 1024 * 1024);
        drop(stage);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cancellation_waits_for_descendants_and_stops_stage_writes() {
        let root = root();
        let ready = root.join("ready");
        let leak = root.join("leak");
        std::env::set_var("JXL_STAGE_TREE_READY", &ready);
        std::env::set_var("JXL_STAGE_TREE_LEAK", &leak);
        let cancel = Arc::new(AtomicBool::new(false));
        let signal = cancel.clone();
        let ready_copy = ready.clone();
        let canceller = thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(4);
            while !ready_copy.exists() && Instant::now() < until {
                thread::sleep(Duration::from_millis(5));
            }
            assert!(ready_copy.exists());
            signal.store(true, Ordering::Release);
        });
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        let result = run_to_stage(
            &std::env::current_exe().unwrap(),
            &args("fixture_descendant"),
            &stage,
            4096,
            &cancel,
            Duration::from_secs(5),
        );
        canceller.join().unwrap();
        assert!(matches!(result, Err(ToolError::Cancelled)));
        let partial = fs::read(stage.path()).unwrap();
        thread::sleep(Duration::from_millis(900));
        assert_eq!(fs::read(stage.path()).unwrap(), partial);
        assert!(!leak.exists());
        std::env::remove_var("JXL_STAGE_TREE_READY");
        std::env::remove_var("JXL_STAGE_TREE_LEAK");
        drop(stage);
        fs::remove_dir_all(root).unwrap();
    }
}
