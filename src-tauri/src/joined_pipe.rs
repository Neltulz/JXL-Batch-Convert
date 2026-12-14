//! Experimental, bounded Windows pipe reader; not used by conversion.
//! It only owns memory, never a stage writer. If an operating-system read cannot
//! be cancelled before the deadline, the caller receives an error and the
//! detached reader may outlive it. Do not use it to write user or stage files.
use std::{
    io::{self, Read},
    os::windows::io::AsRawHandle,
    process::ChildStdout,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[link(name = "Kernel32")]
unsafe extern "system" {
    fn CancelSynchronousIo(thread: *mut std::ffi::c_void) -> i32;
    fn CancelIoEx(file: *mut std::ffi::c_void, overlapped: *mut std::ffi::c_void) -> i32;
}

#[derive(Debug)]
pub enum PipeResult {
    Complete(Vec<u8>),
    TooLarge,
    Cancelled,
}
pub struct JoinedPipe {
    thread: Option<JoinHandle<()>>,
    receiver: mpsc::Receiver<io::Result<PipeResult>>,
    cancelled: Arc<AtomicBool>,
    _pipe: Arc<Mutex<ChildStdout>>,
    raw_pipe: usize,
}
impl JoinedPipe {
    pub fn start(pipe: ChildStdout, limit: usize) -> io::Result<Self> {
        if limit == 0 || limit > 16 * 1024 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid pipe limit",
            ));
        }
        let (sender, receiver) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        let raw_pipe = pipe.as_raw_handle() as usize;
        let pipe = Arc::new(Mutex::new(pipe));
        let reader = pipe.clone();
        let thread = thread::spawn(move || {
            let mut output = Vec::new();
            let mut buffer = [0u8; 8192];
            let result = loop {
                if flag.load(Ordering::Acquire) {
                    break Ok(PipeResult::Cancelled);
                }
                let read = match reader.lock() {
                    Ok(mut pipe) => pipe.read(&mut buffer),
                    Err(_) => break Err(io::Error::other("Pipe lock poisoned")),
                };
                match read {
                    Ok(0) => break Ok(PipeResult::Complete(output)),
                    Ok(n) if n > limit.saturating_sub(output.len()) => {
                        break Ok(PipeResult::TooLarge)
                    }
                    Ok(n) => output.extend_from_slice(&buffer[..n]),
                    Err(_) if flag.load(Ordering::Acquire) => break Ok(PipeResult::Cancelled),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => break Err(e),
                }
            };
            let _ = sender.send(result);
        });
        Ok(Self {
            thread: Some(thread),
            receiver,
            cancelled,
            _pipe: pipe,
            raw_pipe,
        })
    }
    fn join_result(&mut self, result: io::Result<PipeResult>) -> io::Result<PipeResult> {
        if self
            .thread
            .take()
            .expect("reader already joined")
            .join()
            .is_err()
        {
            return Err(io::Error::other("Pipe reader panicked"));
        }
        result
    }
    pub fn wait(mut self, timeout: Duration) -> io::Result<PipeResult> {
        match self.receiver.recv_timeout(timeout) {
            Ok(result) => self.join_result(result),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.cancel_and_join(Duration::from_secs(2))?;
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Pipe read timed out",
                ))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(io::Error::other("Pipe reader stopped unexpectedly"))
            }
        }
    }
    pub fn cancel_and_join(mut self, timeout: Duration) -> io::Result<PipeResult> {
        self.cancelled.store(true, Ordering::Release);
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| io::Error::other("Invalid cancellation timeout"))?;
        loop {
            // Retry closes the race where cancellation arrives between the
            // worker checking the flag and entering its blocking ReadFile.
            if let Some(thread) = &self.thread {
                unsafe {
                    CancelIoEx(self.raw_pipe as *mut _, std::ptr::null_mut());
                    CancelSynchronousIo(thread.as_raw_handle());
                }
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Pipe reader could not be joined",
                ));
            }
            match self
                .receiver
                .recv_timeout(remaining.min(Duration::from_millis(10)))
            {
                Ok(result) => return self.join_result(result),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other("Pipe reader stopped unexpectedly"))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Write,
        process::{Child, Command, Stdio},
    };
    fn spawn(mode: &str) -> Child {
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "joined_pipe::tests::child_fixture",
                "--nocapture",
            ])
            .env("JXL_PIPE_FIXTURE", mode)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }
    #[test]
    fn child_fixture() {
        match std::env::var("JXL_PIPE_FIXTURE").as_deref() {
            Ok("hold") => thread::sleep(Duration::from_secs(5)),
            Ok("descendant") => {
                Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "joined_pipe::tests::child_fixture",
                        "--nocapture",
                    ])
                    .env("JXL_PIPE_FIXTURE", "grandchild")
                    .stdin(Stdio::null())
                    .stdout(Stdio::inherit())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap();
            }
            Ok("grandchild") => thread::sleep(Duration::from_millis(1200)),
            Ok("overflow") => {
                std::io::stdout().write_all(&vec![42; 100_000]).unwrap();
            }
            _ => {}
        }
    }
    #[test]
    fn cancels_blocked_reader_and_joins_even_when_writer_remains_open() {
        let mut child = spawn("hold");
        let pipe = JoinedPipe::start(child.stdout.take().unwrap(), 4096).unwrap();
        thread::sleep(Duration::from_millis(100));
        assert!(matches!(
            pipe.cancel_and_join(Duration::from_secs(2)).unwrap(),
            PipeResult::Cancelled
        ));
        child.kill().unwrap();
        child.wait().unwrap();
    }
    #[test]
    fn inherited_descendant_pipe_can_be_cancelled_and_joined() {
        let mut child = spawn("descendant");
        let pipe = JoinedPipe::start(child.stdout.take().unwrap(), 4096).unwrap();
        assert!(child.wait().unwrap().success());
        assert!(matches!(
            pipe.cancel_and_join(Duration::from_secs(2)).unwrap(),
            PipeResult::Cancelled
        ));
    }
    #[test]
    fn oversized_stream_is_rejected_without_unbounded_memory() {
        let mut child = spawn("overflow");
        let pipe = JoinedPipe::start(child.stdout.take().unwrap(), 1024).unwrap();
        assert!(matches!(
            pipe.wait(Duration::from_secs(2)).unwrap(),
            PipeResult::TooLarge
        ));
        let _ = child.kill();
        let _ = child.wait();
    }
    #[test]
    fn immediate_cancellation_and_timeout_do_not_leave_blocked_readers() {
        for _ in 0..8 {
            let mut child = spawn("hold");
            let pipe = JoinedPipe::start(child.stdout.take().unwrap(), 1024).unwrap();
            assert!(matches!(
                pipe.cancel_and_join(Duration::from_secs(2)).unwrap(),
                PipeResult::Cancelled
            ));
            let _ = child.kill();
            let _ = child.wait();
        }
        let mut child = spawn("hold");
        let pipe = JoinedPipe::start(child.stdout.take().unwrap(), 1024).unwrap();
        assert!(
            matches!(pipe.wait(Duration::from_millis(50)), Err(ref e) if e.kind() == io::ErrorKind::TimedOut)
        );
        let _ = child.kill();
        let _ = child.wait();
    }
}
impl Drop for JoinedPipe {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(thread) = &self.thread {
            unsafe {
                CancelIoEx(self.raw_pipe as *mut _, std::ptr::null_mut());
                CancelSynchronousIo(thread.as_raw_handle());
            }
        }
    }
}
