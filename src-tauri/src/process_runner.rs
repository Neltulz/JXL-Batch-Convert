//! Bounded, cancellable execution of an already-selected image tool.
//!
//! This is a backend primitive, not an IPC command. Callers must choose trusted
//! executables and validate arguments before calling it. On Windows it hides the
//! console and invokes the executable directly, without a shell. On Windows it
//! suspends the child before assigning a kill-on-close job, then resumes it.
//! This primitive alone does not authorize original-file actions.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread;
use std::time::{Duration, Instant};

const STDOUT_LIMIT: usize = 64_000;
const STDERR_LIMIT: usize = 16_000;
const POLL_INTERVAL: Duration = Duration::from_millis(10);
// Inherited pipes in a grandchild must not leave the caller waiting forever.
const PIPE_CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

#[cfg(windows)]
pub(crate) mod windows_job {
    use std::{
        io,
        mem::{size_of, zeroed},
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::Child,
        ptr, thread,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD,
                THREADENTRY32,
            },
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation,
                JobObjectExtendedLimitInformation, QueryInformationJobObject,
                SetInformationJobObject, TerminateJobObject,
                JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
            },
            Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
        },
    };

    pub struct Job(OwnedHandle);
    impl Job {
        pub fn new() -> io::Result<Self> {
            Self::with_process_memory_limit(None)
        }

        /// Optional per-process committed-memory ceiling for an isolated job.
        /// This is not an aggregate job limit and does not cap all mapped memory.
        pub fn with_process_memory_limit(limit: Option<usize>) -> io::Result<Self> {
            if limit == Some(0) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Memory limit must be nonzero",
                ));
            }
            let raw = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = Self(unsafe { OwnedHandle::from_raw_handle(raw) });
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if let Some(bytes) = limit {
                info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
                info.ProcessMemoryLimit = bytes;
            }
            if unsafe {
                SetInformationJobObject(
                    job.0.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(job)
        }

        /// The process was created suspended, so it cannot spawn a descendant
        /// before it has been assigned to the job.
        pub fn assign_and_resume(&self, child: &Child) -> io::Result<()> {
            if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) }
                == 0
            {
                return Err(io::Error::last_os_error());
            }
            let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
            let mut entry: THREADENTRY32 = unsafe { zeroed() };
            entry.dwSize = size_of::<THREADENTRY32>() as u32;
            if unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut thread_id = None;
            loop {
                if entry.th32OwnerProcessID == child.id() {
                    if thread_id.replace(entry.th32ThreadID).is_some() {
                        return Err(io::Error::other("Suspended process has multiple threads"));
                    }
                }
                if unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) } == 0 {
                    let code = unsafe { GetLastError() };
                    if code != ERROR_NO_MORE_FILES {
                        return Err(io::Error::from_raw_os_error(code as i32));
                    }
                    break;
                }
            }
            let id =
                thread_id.ok_or_else(|| io::Error::other("Suspended process thread not found"))?;
            let raw = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, id) };
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            let thread = unsafe { OwnedHandle::from_raw_handle(raw) };
            // A newly created suspended thread must have exactly one suspend.
            if unsafe { ResumeThread(thread.as_raw_handle()) } != 1 {
                return Err(io::Error::other(
                    "Could not resume suspended process thread",
                ));
            }
            Ok(())
        }

        pub fn terminate_and_wait(&self) -> io::Result<()> {
            if unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
                if unsafe {
                    QueryInformationJobObject(
                        self.0.as_raw_handle(),
                        JobObjectBasicAccountingInformation,
                        &mut info as *mut _ as *mut _,
                        size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                        ptr::null_mut(),
                    )
                } == 0
                {
                    return Err(io::Error::last_os_error());
                }
                if info.ActiveProcesses == 0 {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "Timed out stopping image tool process tree",
                    ));
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{os::windows::process::CommandExt, process::Command};

        #[test]
        fn limited_process_rejects_large_allocation() {
            const CHILD: &str = "JXLBC_TEST_JOB_MEMORY_CHILD";
            if std::env::var_os(CHILD).is_some() {
                let layout = std::alloc::Layout::from_size_align(256 * 1024 * 1024, 4096).unwrap();
                let ptr = unsafe { std::alloc::alloc(layout) };
                if !ptr.is_null() {
                    unsafe { std::alloc::dealloc(ptr, layout) };
                    panic!("allocation unexpectedly succeeded under process memory limit");
                }
                return;
            }
            assert!(Job::with_process_memory_limit(Some(0)).is_err());
            let job = Job::with_process_memory_limit(Some(64 * 1024 * 1024)).unwrap();
            let mut child = Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg("process_runner::windows_job::tests::limited_process_rejects_large_allocation")
                .env(CHILD, "1")
                .creation_flags(0x0800_0000 | 0x0000_0004)
                .spawn()
                .unwrap();
            job.assign_and_resume(&child).unwrap();
            assert!(child.wait().unwrap().success());
        }
    }
}

#[derive(Debug)]
pub struct ToolOutput {
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Busy,
    DiskFull,
    PathTooLong,
    Other,
}

#[derive(Debug)]
pub enum ToolError {
    Cancelled,
    TimedOut,
    Io(io::Error),
    OutputNotClosed,
    OutputTooLarge,
    Failed {
        code: Option<i32>,
        stderr: String,
        kind: FailureKind,
    },
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => write!(f, "Conversion cancelled"),
            Self::TimedOut => write!(f, "Image tool timed out"),
            Self::Io(error) => write!(f, "Image tool I/O error: {error}"),
            Self::OutputNotClosed => write!(f, "Image tool output pipes did not close"),
            Self::OutputTooLarge => write!(f, "Image tool output exceeded the permitted size"),
            Self::Failed { code, stderr, .. } => {
                if stderr.trim().is_empty() {
                    write!(f, "Image tool exited with code {code:?}")
                } else {
                    write!(f, "{}", stderr.trim())
                }
            }
        }
    }
}

impl std::error::Error for ToolError {}

fn append_tail(buffer: &mut Vec<u8>, bytes: &[u8], limit: usize) {
    if bytes.len() >= limit {
        buffer.clear();
        buffer.extend_from_slice(&bytes[bytes.len() - limit..]);
    } else {
        let remove = (buffer.len() + bytes.len()).saturating_sub(limit);
        buffer.drain(..remove);
        buffer.extend_from_slice(bytes);
    }
}

pub(crate) fn read_pipe<R: Read + Send + 'static>(
    mut reader: R,
    limit: usize,
    sender: mpsc::Sender<io::Result<(Vec<u8>, bool)>>,
) {
    thread::spawn(move || {
        let mut tail = Vec::with_capacity(limit);
        let mut buffer = [0u8; 8192];
        let mut total = 0usize;
        let result = loop {
            match reader.read(&mut buffer) {
                Ok(0) => break Ok((tail, total > limit)),
                Ok(n) => {
                    total = total.saturating_add(n);
                    append_tail(&mut tail, &buffer[..n], limit);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(e),
            }
        };
        let _ = sender.send(result);
    });
}

pub(crate) fn classify(stderr: &str) -> FailureKind {
    let text = stderr.to_ascii_lowercase();
    if text.contains("sharing violation") || text.contains("used by another process") {
        FailureKind::Busy
    } else if text.contains("no space left on device")
        || text.contains("not enough space")
        || text.contains("not enough disk space")
        || text.contains("disk full")
        || text.contains("disk is full")
    {
        FailureKind::DiskFull
    } else if text.contains("filename or extension is too long")
        || text.contains("file name too long")
        || text.contains("path too long")
    {
        FailureKind::PathTooLong
    } else {
        FailureKind::Other
    }
}

pub(crate) fn receive_pipe(
    receiver: &mpsc::Receiver<io::Result<(Vec<u8>, bool)>>,
    deadline: Instant,
) -> Result<(Vec<u8>, bool), ToolError> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    match receiver.recv_timeout(remaining) {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(error)) => Err(ToolError::Io(error)),
        Err(_) => Err(ToolError::OutputNotClosed),
    }
}

/// Blocks the calling worker thread, never the UI thread. `cancel` must remain
/// set until the call returns. Output memory is bounded even for noisy tools.
pub fn run_tool(
    executable: &Path,
    args: &[OsString],
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<ToolOutput, ToolError> {
    let (stdout, _, stderr) = run_inner(executable, args, cancel, timeout, STDOUT_LIMIT, None, None)?;
    Ok(ToolOutput {
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr,
    })
}

/// Capture complete bounded binary stdout using the same process-tree and
/// cancellation guarantees as text tools. Oversize output is never truncated.
pub fn run_tool_binary(
    executable: &Path,
    args: &[OsString],
    cancel: &AtomicBool,
    timeout: Duration,
    max_bytes: usize,
) -> Result<Vec<u8>, ToolError> {
    if max_bytes == 0 || max_bytes > 16 * 1024 * 1024 {
        return Err(ToolError::OutputTooLarge);
    }
    let (bytes, exceeded, _) = run_inner(executable, args, cancel, timeout, max_bytes, None, None)?;
    if exceeded {
        Err(ToolError::OutputTooLarge)
    } else {
        Ok(bytes)
    }
}

/// A larger hard-bounded capture for admitted PNG verification jobs. Callers
/// must reserve memory for the encoded output and independently decoded pixels.
pub(crate) fn run_png_verification_binary(
    executable: &Path,
    args: &[OsString],
    cancel: &AtomicBool,
    timeout: Duration,
    max_bytes: usize,
) -> Result<Vec<u8>, ToolError> {
    run_png_verification_binary_with_input(executable, args, cancel, timeout, max_bytes, None)
}

pub(crate) fn run_png_verification_binary_with_input(
    executable: &Path,
    args: &[OsString],
    cancel: &AtomicBool,
    timeout: Duration,
    max_bytes: usize,
    input: Option<std::fs::File>,
) -> Result<Vec<u8>, ToolError> {
    if max_bytes == 0 || max_bytes > crate::still_format::MAX_SAMPLE_BYTES * 9 / 8 + 1024 * 1024 {
        return Err(ToolError::OutputTooLarge);
    }
    let (bytes, exceeded, _) = run_inner(executable, args, cancel, timeout, max_bytes, None, input)?;
    if exceeded {
        Err(ToolError::OutputTooLarge)
    } else {
        Ok(bytes)
    }
}

#[cfg(windows)]
pub(crate) fn run_tool_binary_limited(
    executable: &Path,
    args: &[OsString],
    cancel: &AtomicBool,
    timeout: Duration,
    max_bytes: usize,
    memory_bytes: usize,
) -> Result<(Vec<u8>, String), ToolError> {
    if max_bytes == 0 || max_bytes > 16 * 1024 * 1024 || memory_bytes == 0 {
        return Err(ToolError::OutputTooLarge);
    }
    run_raster_binary_limited(executable, args, cancel, timeout, max_bytes, memory_bytes, None)
}

/// Only reserved still-image jobs may capture large raw sample buffers.
/// Keep the smaller per-call ceiling for the other helper protocols.
#[cfg(windows)]
pub(crate) fn run_raster_binary_limited(
    executable: &Path,
    args: &[OsString],
    cancel: &AtomicBool,
    timeout: Duration,
    max_bytes: usize,
    memory_bytes: usize,
    input: Option<std::fs::File>,
) -> Result<(Vec<u8>, String), ToolError> {
    if max_bytes == 0 || max_bytes > crate::still_format::MAX_SAMPLE_BYTES || memory_bytes == 0 {
        return Err(ToolError::OutputTooLarge);
    }
    let (bytes, exceeded, stderr) = run_inner(
        executable,
        args,
        cancel,
        timeout,
        max_bytes,
        Some(memory_bytes),
        input,
    )?;
    if exceeded {
        Err(ToolError::OutputTooLarge)
    } else {
        Ok((bytes, stderr))
    }
}

fn run_inner(
    executable: &Path,
    args: &[OsString],
    cancel: &AtomicBool,
    timeout: Duration,
    stdout_limit: usize,
    memory_limit: Option<usize>,
    input: Option<std::fs::File>,
) -> Result<(Vec<u8>, bool, String), ToolError> {
    if cancel.load(Ordering::Acquire) {
        return Err(ToolError::Cancelled);
    }
    let mut command = Command::new(executable);
    command
        .args(args)
        .stdin(input.map(Stdio::from).unwrap_or_else(Stdio::null))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000 | 0x0000_0004); // CREATE_NO_WINDOW | CREATE_SUSPENDED
    }
    #[cfg(windows)]
    let job = windows_job::Job::with_process_memory_limit(memory_limit).map_err(ToolError::Io)?;
    #[cfg(not(windows))]
    let _ = memory_limit;
    let mut child = command.spawn().map_err(ToolError::Io)?;
    #[cfg(windows)]
    if let Err(error) = job.assign_and_resume(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ToolError::Io(error));
    }
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let (out_tx, out_rx) = mpsc::channel();
    let (err_tx, err_rx) = mpsc::channel();
    read_pipe(stdout, stdout_limit, out_tx);
    read_pipe(stderr, STDERR_LIMIT, err_tx);
    let start = Instant::now();
    let status: ExitStatus = loop {
        if cancel.load(Ordering::Acquire) {
            #[cfg(windows)]
            {
                let result = job.terminate_and_wait();
                let _ = child.wait();
                result.map_err(ToolError::Io)?;
                return Err(ToolError::Cancelled);
            }
            #[cfg(not(windows))]
            {
                if let Err(error) = child.kill() {
                    if child.try_wait().map_err(ToolError::Io)?.is_none() {
                        return Err(ToolError::Io(error));
                    }
                }
                child.wait().map_err(ToolError::Io)?;
                return Err(ToolError::Cancelled);
            }
        }
        if start.elapsed() >= timeout {
            #[cfg(windows)]
            {
                let result = job.terminate_and_wait();
                let _ = child.wait();
                result.map_err(ToolError::Io)?;
                return Err(ToolError::TimedOut);
            }
            #[cfg(not(windows))]
            {
                if let Err(error) = child.kill() {
                    if child.try_wait().map_err(ToolError::Io)?.is_none() {
                        return Err(ToolError::Io(error));
                    }
                }
                child.wait().map_err(ToolError::Io)?;
                return Err(ToolError::TimedOut);
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(POLL_INTERVAL),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ToolError::Io(error));
            }
        }
    };
    // Do not return while descendants can continue modifying output files.
    #[cfg(windows)]
    job.terminate_and_wait().map_err(ToolError::Io)?;
    let deadline = Instant::now() + PIPE_CLOSE_TIMEOUT;
    let (stdout, exceeded) = receive_pipe(&out_rx, deadline)?;
    let (stderr, _) = receive_pipe(&err_rx, deadline)?;
    let stderr = String::from_utf8_lossy(&stderr).into_owned();
    if cancel.load(Ordering::Acquire) {
        return Err(ToolError::Cancelled);
    }
    if status.success() {
        Ok((stdout, exceeded, stderr))
    } else {
        Err(ToolError::Failed {
            code: status.code(),
            kind: classify(&stderr),
            stderr,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    fn child(name: &str, timeout: Duration, cancel: &AtomicBool) -> Result<ToolOutput, ToolError> {
        let exe = std::env::current_exe().unwrap();
        let args = [
            "--exact".into(),
            format!("process_runner::tests::{name}").into(),
            "--nocapture".into(),
        ];
        run_tool(&exe, &args, cancel, timeout)
    }
    fn in_child() -> bool {
        std::env::args().any(|arg| arg == "--exact")
    }
    #[test]
    fn fixture_output() {
        if in_child() {
            print!("{}", "x".repeat(90_000));
            eprint!("warning");
        }
    }
    #[test]
    fn fixture_fail() {
        if in_child() {
            eprint!("Sharing violation");
            std::process::exit(3);
        }
    }
    #[test]
    fn fixture_sleep() {
        if in_child() {
            thread::sleep(Duration::from_secs(3));
        }
    }
    #[cfg(windows)]
    #[test]
    fn fixture_grandchild() {
        if in_child() {
            thread::sleep(Duration::from_millis(700));
            std::fs::write(std::env::var_os("JXL_TEST_TREE_LEAK").unwrap(), b"alive").unwrap();
        }
    }
    #[cfg(windows)]
    #[test]
    fn fixture_spawn_descendant() {
        if in_child() {
            let exe = std::env::current_exe().unwrap();
            let _descendant = Command::new(exe)
                .args([
                    "--exact",
                    "process_runner::tests::fixture_grandchild",
                    "--nocapture",
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            std::fs::write(std::env::var_os("JXL_TEST_TREE_READY").unwrap(), b"ready").unwrap();
            thread::sleep(Duration::from_secs(5));
        }
    }
    #[cfg(windows)]
    #[test]
    fn cancellation_terminates_descendants_before_return() {
        let dir = std::env::temp_dir().join(format!(
            "jxl-job-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let ready = dir.join("ready");
        let leak = dir.join("leak");
        std::env::set_var("JXL_TEST_TREE_READY", &ready);
        std::env::set_var("JXL_TEST_TREE_LEAK", &leak);
        let flag = Arc::new(AtomicBool::new(false));
        let signal = flag.clone();
        let ready_for_thread = ready.clone();
        let canceller = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !ready_for_thread.exists() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            assert!(
                ready_for_thread.exists(),
                "fixture did not start its descendant"
            );
            signal.store(true, Ordering::Release);
        });
        let result = child("fixture_spawn_descendant", Duration::from_secs(6), &flag);
        canceller.join().unwrap();
        assert!(matches!(result, Err(ToolError::Cancelled)), "{result:?}");
        thread::sleep(Duration::from_millis(900));
        assert!(!leak.exists(), "descendant ran after cancellation");
        std::env::remove_var("JXL_TEST_TREE_READY");
        std::env::remove_var("JXL_TEST_TREE_LEAK");
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bounds_output_and_collects_both_pipes() {
        let result = child(
            "fixture_output",
            Duration::from_secs(5),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(result.stdout.len() <= STDOUT_LIMIT);
        assert!(result.stdout.contains('x'));
        assert!(result.stderr.contains("warning"));
    }
    #[test]
    fn reports_failure_and_classification() {
        match child(
            "fixture_fail",
            Duration::from_secs(5),
            &AtomicBool::new(false),
        ) {
            Err(ToolError::Failed { code, kind, .. }) => {
                assert_eq!(code, Some(3));
                assert_eq!(kind, FailureKind::Busy);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
    #[test]
    fn timeout_stops_child() {
        assert!(matches!(
            child(
                "fixture_sleep",
                Duration::from_millis(50),
                &AtomicBool::new(false)
            ),
            Err(ToolError::TimedOut)
        ));
    }
    #[test]
    fn precancel_does_not_start_child() {
        assert!(matches!(
            child(
                "fixture_sleep",
                Duration::from_secs(5),
                &AtomicBool::new(true)
            ),
            Err(ToolError::Cancelled)
        ));
    }
    #[test]
    fn cancellation_stops_running_child() {
        let flag = Arc::new(AtomicBool::new(false));
        let setter = flag.clone();
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            setter.store(true, Ordering::Release);
        });
        assert!(matches!(
            child("fixture_sleep", Duration::from_secs(5), &flag),
            Err(ToolError::Cancelled)
        ));
        t.join().unwrap();
    }
    #[test]
    fn classifies_known_failures() {
        assert_eq!(classify("Disk is full"), FailureKind::DiskFull);
        assert_eq!(classify("Path too long"), FailureKind::PathTooLong);
        assert_eq!(classify("bad image"), FailureKind::Other);
    }
}
