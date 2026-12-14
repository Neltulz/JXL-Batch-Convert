//! Experimental owner-thread pipe-to-writer foundation; not used by conversion.
//! The caller must exclusively own the read handle and terminate/join the child
//! process tree on every return path. Sink writes can block on filesystem I/O;
//! this primitive guarantees no writes after return, not prompt disk cancellation.
use std::{
    io::{self, Read, Write},
    os::windows::io::AsRawHandle,
    process::ChildStdout,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

#[link(name = "Kernel32")]
unsafe extern "system" {
    fn PeekNamedPipe(
        pipe: *mut std::ffi::c_void,
        buffer: *mut std::ffi::c_void,
        size: u32,
        read: *mut u32,
        available: *mut u32,
        left: *mut u32,
    ) -> i32;
}

/// Poll the sole reader handle before each overlapped-backed ChildStdout read.
/// At most `limit` bytes are ever written; the caller-provided writer stays on
/// this thread and is never moved into a detached worker.
pub fn copy<W: Write>(
    pipe: &mut ChildStdout,
    sink: &mut W,
    cancel: &AtomicBool,
    timeout: Duration,
    limit: u64,
) -> io::Result<u64> {
    if limit == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid output limit",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::other("Invalid deadline"))?;
    let mut total = 0u64;
    let mut buf = [0u8; 16 * 1024];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Pipe copy cancelled",
            ));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Pipe copy timed out",
            ));
        }
        let mut available = 0u32;
        let ok = unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            if matches!(error.raw_os_error(), Some(109 | 232)) {
                return Ok(total);
            }
            return Err(error);
        }
        if available == 0 {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        let remaining = limit.saturating_sub(total);
        let amount = (available as usize)
            .min(buf.len())
            .min(usize::try_from(remaining.saturating_add(1)).unwrap_or(usize::MAX));
        let read = pipe.read(&mut buf[..amount])?;
        if read == 0 {
            return Ok(total);
        }
        if read as u64 > remaining {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Encoded output exceeded its limit",
            ));
        }
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Pipe copy cancelled",
            ));
        }
        sink.write_all(&buf[..read])?;
        total += read as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::{Child, Command, Stdio},
        sync::Arc,
    };
    fn spawn(mode: &str) -> Child {
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "polled_pipe::tests::child_fixture",
                "--nocapture",
            ])
            .env("JXL_POLLED_FIXTURE", mode)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }
    #[test]
    fn child_fixture() {
        match std::env::var("JXL_POLLED_FIXTURE").as_deref() {
            Ok("slow") => {
                std::io::stdout().write_all(b"first").unwrap();
                std::io::stdout().flush().unwrap();
                thread::sleep(Duration::from_millis(300));
                let _ = std::io::stdout().write_all(b"later");
            }
            Ok("descendant") => {
                Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "polled_pipe::tests::child_fixture",
                        "--nocapture",
                    ])
                    .env("JXL_POLLED_FIXTURE", "hold")
                    .stdout(Stdio::inherit())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap();
            }
            Ok("hold") => thread::sleep(Duration::from_millis(1000)),
            Ok("overflow") => {
                let _ = std::io::stdout().write_all(&vec![42; 100_000]);
            }
            _ => {}
        }
    }
    struct CancelAfterWrite {
        bytes: Vec<u8>,
        flag: Arc<AtomicBool>,
    }
    impl Write for CancelAfterWrite {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.bytes.extend_from_slice(bytes);
            self.flag.store(true, Ordering::Release);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    #[test]
    fn cancellation_has_no_writes_after_return() {
        let mut child = spawn("slow");
        let mut pipe = child.stdout.take().unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let mut sink = CancelAfterWrite {
            bytes: Vec::new(),
            flag: flag.clone(),
        };
        assert!(
            matches!(copy(&mut pipe,&mut sink,&flag,Duration::from_secs(3),4096),Err(ref e) if e.kind()==io::ErrorKind::Interrupted)
        );
        let before = sink.bytes.clone();
        child.wait().unwrap();
        assert_eq!(sink.bytes, before);
    }
    #[test]
    fn timeout_with_inherited_descendant_has_no_late_writes() {
        let mut child = spawn("descendant");
        let mut pipe = child.stdout.take().unwrap();
        assert!(child.wait().unwrap().success());
        let mut sink = Vec::new();
        assert!(
            matches!(copy(&mut pipe,&mut sink,&AtomicBool::new(false),Duration::from_millis(100),4096),Err(ref e) if e.kind()==io::ErrorKind::TimedOut)
        );
        let before = sink.clone();
        thread::sleep(Duration::from_millis(1100));
        assert_eq!(sink, before);
    }
    #[test]
    fn rejects_overflow_without_writing_past_limit() {
        let mut child = spawn("overflow");
        let mut pipe = child.stdout.take().unwrap();
        let mut sink = Vec::new();
        assert!(copy(
            &mut pipe,
            &mut sink,
            &AtomicBool::new(false),
            Duration::from_secs(2),
            1024
        )
        .is_err());
        assert!(sink.len() <= 1024);
        let _ = child.kill();
        let _ = child.wait();
    }
}
