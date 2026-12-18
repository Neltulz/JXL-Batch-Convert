//! Shared worker-thread resource admission and live monitoring.
use crate::{batch_scheduler::BatchControl, resource_estimate::JobResources};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceReserves {
    disk_mib: u64,
    memory_mib: u64,
    job_memory_mib: u64,
}
impl ResourceReserves {
    pub fn new(disk_mib: u64, memory_mib: u64) -> io::Result<Self> {
        if !(64..=1_048_576).contains(&disk_mib) || !(128..=1_048_576).contains(&memory_mib) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid resource reserves",
            ));
        }
        Ok(Self {
            disk_mib,
            memory_mib,
            job_memory_mib: 512,
        })
    }
    pub fn disk_mib(self) -> u64 {
        self.disk_mib
    }
    pub fn memory_mib(self) -> u64 {
        self.memory_mib
    }
    pub fn with_job_memory_mib(mut self, job_memory_mib: u64) -> io::Result<Self> {
        if !(128..=1_048_576).contains(&job_memory_mib) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid estimated per-job memory",
            ));
        }
        self.job_memory_mib = job_memory_mib;
        Ok(self)
    }
    pub fn job_memory_mib(self) -> u64 {
        self.job_memory_mib
    }
}
impl Default for ResourceReserves {
    fn default() -> Self {
        Self {
            disk_mib: 256,
            memory_mib: 512,
            job_memory_mib: 512,
        }
    }
}

#[cfg(windows)]
pub fn live_probe(paths: &[PathBuf], reserves: ResourceReserves) -> io::Result<()> {
    use crate::resource_estimate::{available_disk, available_memory};
    if available_memory()? < reserves.memory_mib * 1024 * 1024 {
        return Err(io::Error::other(format!(
            "Available memory fell below the {} MiB reserve",
            reserves.memory_mib
        )));
    }
    for path in paths {
        let existing = path
            .ancestors()
            .find(|p| p.is_dir())
            .ok_or_else(|| io::Error::other("Storage volume unavailable"))?;
        if available_disk(existing)? < reserves.disk_mib * 1024 * 1024 {
            return Err(io::Error::other(format!(
                "Free disk space fell below the {} MiB reserve",
                reserves.disk_mib
            )));
        }
    }
    Ok(())
}
#[cfg(not(windows))]
pub fn live_probe(_: &[PathBuf], _: ResourceReserves) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Resource probes require Windows",
    ))
}

pub fn monitor<F: Fn() -> io::Result<()>>(
    done: &AtomicBool,
    child_cancel: &AtomicBool,
    user_cancel: &AtomicBool,
    control: &BatchControl,
    failure: &Mutex<Option<String>>,
    probe: F,
) {
    while !done.load(Ordering::Acquire) {
        if user_cancel.load(Ordering::Relaxed) || control.is_cancelled() {
            child_cancel.store(true, Ordering::Release);
            control.cancel();
            break;
        }
        if let Err(error) = probe() {
            if let Ok(mut slot) = failure.lock() {
                *slot = Some(error.to_string());
            }
            child_cancel.store(true, Ordering::Release);
            control.cancel();
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
pub struct StopMonitor<'a>(pub &'a AtomicBool);
impl Drop for StopMonitor<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Runs one job under the same cooperative live resource monitor as batches.
pub(crate) fn monitored<T>(
    cancel: &AtomicBool,
    probe: impl Fn() -> io::Result<()> + Sync,
    work: impl FnOnce(&AtomicBool) -> io::Result<T>,
) -> io::Result<T> {
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Conversion cancelled",
        ));
    }
    probe()?;
    let done = AtomicBool::new(false);
    let child_cancel = AtomicBool::new(false);
    let failure = Mutex::new(None);
    let control = BatchControl::new();
    let result = std::thread::scope(|scope| {
        scope.spawn(|| monitor(&done, &child_cancel, cancel, &control, &failure, &probe));
        let _stop = StopMonitor(&done);
        work(&child_cancel)
    });
    if let Some(reason) = failure
        .into_inner()
        .map_err(|_| io::Error::other("Resource monitor lock poisoned"))?
    {
        return Err(io::Error::other(format!("Conversion stopped: {reason}")));
    }
    result
}

#[cfg(windows)]
pub fn probe_resources(
    directory: &Path,
    journal: &Path,
    estimate: JobResources,
    active: JobResources,
    reserves: ResourceReserves,
) -> io::Result<()> {
    use crate::resource_estimate::{available_disk, available_memory, check_headroom};
    let existing = journal
        .ancestors()
        .find(|path| path.is_dir())
        .ok_or_else(|| io::Error::other("Journal volume unavailable"))?;
    let mut volumes = vec![available_disk(directory)?, available_disk(existing)?];
    if let Some(source_drive) = crate::batch_staging::current_source_drive()? {
        volumes.push(available_disk(&source_drive)?);
    }
    check_headroom(
        &volumes,
        available_memory()?,
        reserves.disk_mib,
        reserves.memory_mib,
        estimate,
        active,
    )
    .map_err(io::Error::other)
}
#[cfg(not(windows))]
pub fn probe_resources(
    _: &Path,
    _: &Path,
    _: JobResources,
    _: JobResources,
    _: ResourceReserves,
) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Resource probes require Windows",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reserves_validate_and_preserve_values() {
        assert!(ResourceReserves::new(63, 512).is_err());
        assert!(ResourceReserves::new(256, 127).is_err());
        let values = ResourceReserves::new(1024, 2048).unwrap();
        assert_eq!(values.disk_mib(), 1024);
        assert_eq!(values.memory_mib(), 2048);
        assert!(values.with_job_memory_mib(127).is_err());
        let values = values.with_job_memory_mib(1024).unwrap();
        let estimate =
            crate::resource_estimate::estimate(1, values.job_memory_mib(), None).unwrap();
        assert!(estimate.memory_bytes >= 1024 * 1024 * 1024);
    }
    #[test]
    fn nondefault_reserves_apply_to_admission() {
        let values = ResourceReserves::new(300, 700).unwrap();
        let none = JobResources {
            memory_bytes: 0,
            temporary_bytes: 0,
            output_bytes: 0,
        };
        let mib = 1024 * 1024;
        assert!(crate::resource_estimate::check_headroom(
            &[299 * mib],
            800 * mib,
            values.disk_mib(),
            values.memory_mib(),
            none,
            none
        )
        .is_err());
        assert!(crate::resource_estimate::check_headroom(
            &[301 * mib],
            699 * mib,
            values.disk_mib(),
            values.memory_mib(),
            none,
            none
        )
        .is_err());
        assert!(crate::resource_estimate::check_headroom(
            &[301 * mib],
            701 * mib,
            values.disk_mib(),
            values.memory_mib(),
            none,
            none
        )
        .is_ok());
    }
}
