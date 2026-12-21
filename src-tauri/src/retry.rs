//! Bounded retries for transient sharing and access errors.
use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

fn retryable(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32 | 33))
        || matches!(
            error.kind(),
            io::ErrorKind::PermissionDenied | io::ErrorKind::WouldBlock
        )
}

/// Runs an operation up to five times, with exponential backoff. Only use this
/// for operations that are safe to repeat after a reported failure.
pub fn retry_locked<T>(
    cancelled: &AtomicBool,
    operation: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    retry_with_delay(cancelled, operation, Duration::from_millis(250), retryable)
}

pub(crate) fn sharing_conflict(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(32 | 33)) || error.kind() == io::ErrorKind::WouldBlock
}

/// Preservation checks run serially before the batch move queue. Limit their
/// backoff to 150 ms per file and never retry a generic access denial.
pub(crate) fn retry_evidence<T>(
    cancelled: &AtomicBool,
    operation: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    retry_with_delay(
        cancelled,
        operation,
        Duration::from_millis(10),
        sharing_conflict,
    )
}

fn retry_with_delay<T>(
    cancelled: &AtomicBool,
    mut operation: impl FnMut() -> io::Result<T>,
    initial_delay: Duration,
    should_retry: fn(&io::Error) -> bool,
) -> io::Result<T> {
    for attempt in 0..5 {
        if cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Operation cancelled",
            ));
        }
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) if attempt < 4 && should_retry(&error) => {
                let delay = initial_delay.saturating_mul(1 << attempt);
                let until = Instant::now() + delay;
                while Instant::now() < until {
                    if cancelled.load(Ordering::Relaxed) {
                        return Err(io::Error::new(
                            io::ErrorKind::Interrupted,
                            "Operation cancelled",
                        ));
                    }
                    thread::sleep(
                        until
                            .saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(25)),
                    );
                }
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn evidence_stops_on_permanent_errors_and_cancellation() {
        for error in [
            io::Error::from_raw_os_error(5),
            io::Error::from(io::ErrorKind::InvalidData),
            io::Error::other("samples differ"),
        ] {
            let mut once = Some(error);
            let result: io::Result<()> = retry_evidence(&AtomicBool::new(false), || {
                Err(once.take().expect("permanent failure retried"))
            });
            assert!(result.is_err());
        }
        let cancelled = AtomicBool::new(false);
        let result: io::Result<()> = retry_evidence(&cancelled, || {
            assert!(!cancelled.swap(true, Ordering::Relaxed));
            Err(io::Error::from_raw_os_error(33))
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn retries_lock_then_succeeds() {
        let mut calls = 0;
        let result = retry_with_delay(
            &AtomicBool::new(false),
            || {
                calls += 1;
                if calls < 3 {
                    Err(io::Error::from_raw_os_error(32))
                } else {
                    Ok(42)
                }
            },
            Duration::ZERO,
            retryable,
        );
        assert_eq!(result.unwrap(), 42);
        assert_eq!(calls, 3);
    }
    #[test]
    fn does_not_retry_unrelated_errors() {
        let mut calls = 0;
        let result: io::Result<()> = retry_with_delay(
            &AtomicBool::new(false),
            || {
                calls += 1;
                Err(io::Error::new(io::ErrorKind::InvalidData, "bad data"))
            },
            Duration::ZERO,
            retryable,
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(calls, 1);
    }
    #[test]
    fn stops_after_five_attempts_and_honors_cancel() {
        let mut calls = 0;
        let result: io::Result<()> = retry_with_delay(
            &AtomicBool::new(false),
            || {
                calls += 1;
                Err(io::Error::from_raw_os_error(32))
            },
            Duration::ZERO,
            retryable,
        );
        assert!(result.is_err());
        assert_eq!(calls, 5);
        let result: io::Result<()> = retry_with_delay(
            &AtomicBool::new(true),
            || panic!("cancelled operation ran"),
            Duration::ZERO,
            retryable,
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }
}
