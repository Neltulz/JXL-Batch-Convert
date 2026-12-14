//! Conservative resource estimates for admission control; availability must be
//! checked again while encoding because system resources can change.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobResources {
    pub memory_bytes: u64,
    pub temporary_bytes: u64,
    pub output_bytes: u64,
}

impl JobResources {
    fn checked_add(self, other: Self) -> Option<Self> {
        Some(Self {
            memory_bytes: self.memory_bytes.checked_add(other.memory_bytes)?,
            temporary_bytes: self.temporary_bytes.checked_add(other.temporary_bytes)?,
            output_bytes: self.output_bytes.checked_add(other.output_bytes)?,
        })
    }
}

#[derive(Default)]
struct BudgetState {
    active: Option<JobResources>,
    count: usize,
}
#[derive(Default)]
struct BudgetShared {
    state: std::sync::Mutex<BudgetState>,
    changed: std::sync::Condvar,
}
#[derive(Default, Clone)]
pub struct ResourceBudget(std::sync::Arc<BudgetShared>);
pub struct Reservation {
    shared: std::sync::Arc<BudgetShared>,
    resources: JobResources,
}

impl ResourceBudget {
    /// Probe is invoked serially with the estimate and current reservations.
    /// Call on a worker thread; a failed probe waits only while jobs are active.
    pub fn reserve<F>(
        &self,
        resources: JobResources,
        cancel: &std::sync::atomic::AtomicBool,
        mut probe: F,
    ) -> std::io::Result<Reservation>
    where
        F: FnMut(JobResources, JobResources) -> std::io::Result<()>,
    {
        use std::sync::atomic::Ordering;
        let mut state = self
            .0
            .state
            .lock()
            .map_err(|_| std::io::Error::other("Resource budget lock poisoned"))?;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "Resource reservation cancelled",
                ));
            }
            let active = state.active.unwrap_or(JobResources {
                memory_bytes: 0,
                temporary_bytes: 0,
                output_bytes: 0,
            });
            match probe(resources, active) {
                Ok(()) => {
                    state.active =
                        Some(active.checked_add(resources).ok_or_else(|| {
                            std::io::Error::other("Resource reservation overflow")
                        })?);
                    state.count += 1;
                    return Ok(Reservation {
                        shared: self.0.clone(),
                        resources,
                    });
                }
                Err(error) if state.count == 0 => return Err(error),
                Err(_) => {
                    state = self
                        .0
                        .changed
                        .wait_timeout(state, std::time::Duration::from_millis(50))
                        .map_err(|_| std::io::Error::other("Resource budget lock poisoned"))?
                        .0;
                }
            }
        }
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            if let Some(active) = &mut state.active {
                active.memory_bytes = active
                    .memory_bytes
                    .saturating_sub(self.resources.memory_bytes);
                active.temporary_bytes = active
                    .temporary_bytes
                    .saturating_sub(self.resources.temporary_bytes);
                active.output_bytes = active
                    .output_bytes
                    .saturating_sub(self.resources.output_bytes);
            }
            state.count = state.count.saturating_sub(1);
        }
        self.shared.changed.notify_all();
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ImageDimensions {
    pub width: u64,
    pub height: u64,
    pub frames: u64,
}

/// Available bytes are supplied by trusted OS probes. Charges every checked
/// volume for all planned disk use, including concurrent jobs, conservatively.
pub fn check_headroom(
    available_disk: &[u64],
    available_memory: u64,
    free_disk_mib: u64,
    free_memory_mib: u64,
    estimate: JobResources,
    active: JobResources,
) -> Result<(), &'static str> {
    if available_disk.is_empty() {
        return Err("Disk availability is unknown");
    }
    let disk = free_disk_mib
        .checked_mul(1024 * 1024)
        .and_then(|v| v.checked_add(estimate.temporary_bytes))
        .and_then(|v| v.checked_add(estimate.output_bytes))
        .and_then(|v| v.checked_add(active.temporary_bytes))
        .and_then(|v| v.checked_add(active.output_bytes))
        .ok_or("Disk estimate overflow")?;
    if available_disk.iter().any(|free| *free < disk) {
        return Err("Insufficient free disk space");
    }
    let memory = free_memory_mib
        .checked_mul(1024 * 1024)
        .and_then(|v| v.checked_add(estimate.memory_bytes))
        .and_then(|v| v.checked_add(active.memory_bytes))
        .ok_or("Memory estimate overflow")?;
    if available_memory < memory {
        return Err("Insufficient available memory");
    }
    Ok(())
}

const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

#[cfg(windows)]
pub fn available_memory() -> std::io::Result<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(status.ullAvailPhys)
}

#[cfg(windows)]
pub fn available_disk(directory: &std::path::Path) -> std::io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    if !directory.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Directory must be absolute",
        ));
    }
    let mut path: Vec<u16> = directory.as_os_str().encode_wide().collect();
    if path.contains(&0) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Invalid directory",
        ));
    }
    path.push(0);
    let mut available = 0;
    if unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(available)
}

pub fn estimate(
    input_bytes: u64,
    memory_mib: u64,
    dimensions: Option<ImageDimensions>,
) -> Result<JobResources, &'static str> {
    let multiply = |a: u64, b: u64| {
        a.checked_mul(b)
            .filter(|v| *v <= MAX_SAFE_INTEGER)
            .ok_or("Resource estimate exceeds supported size")
    };
    let pixels = if let Some(d) = dimensions {
        if d.width == 0 || d.height == 0 || d.frames == 0 {
            return Err("Image dimensions must be positive");
        }
        multiply(multiply(d.width, d.height)?, d.frames)?
    } else {
        0
    };
    let memory = multiply(pixels, 64)?;
    let input = multiply(input_bytes, 2)?;
    Ok(JobResources {
        memory_bytes: multiply(memory_mib, 1024 * 1024)?.max(input).max(memory),
        temporary_bytes: input.max(multiply(pixels, 32)?),
        output_bytes: input.max(multiply(pixels, 16)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn probes_current_system_resources() {
        assert!(available_memory().unwrap() > 0);
        assert!(available_disk(&std::env::temp_dir()).unwrap() > 0);
        assert!(available_disk(std::path::Path::new("relative")).is_err());
    }
    #[test]
    fn minimum_memory_reserve_is_used_for_small_files() {
        assert_eq!(
            estimate(100, 512, None).unwrap(),
            JobResources {
                memory_bytes: 512 * 1024 * 1024,
                temporary_bytes: 200,
                output_bytes: 200
            }
        );
    }
    #[test]
    fn dimensions_and_frames_affect_all_estimates() {
        let d = ImageDimensions {
            width: 4000,
            height: 2000,
            frames: 2,
        };
        assert_eq!(
            estimate(100, 1, Some(d)).unwrap(),
            JobResources {
                memory_bytes: 1_024_000_000,
                temporary_bytes: 512_000_000,
                output_bytes: 256_000_000
            }
        );
    }
    #[test]
    fn rejects_invalid_or_overflowing_dimensions() {
        assert!(estimate(
            1,
            1,
            Some(ImageDimensions {
                width: 0,
                height: 1,
                frames: 1
            })
        )
        .is_err());
        assert!(estimate(
            1,
            1,
            Some(ImageDimensions {
                width: u64::MAX,
                height: 2,
                frames: 1
            })
        )
        .is_err());
        assert!(estimate(u64::MAX, 1, None).is_err());
    }
    #[test]
    fn reserves_space_for_all_active_jobs_on_every_volume() {
        let estimate = JobResources {
            memory_bytes: 100,
            temporary_bytes: 50,
            output_bytes: 50,
        };
        let active = JobResources {
            memory_bytes: 100,
            temporary_bytes: 50,
            output_bytes: 50,
        };
        assert!(check_headroom(&[200, 300], 200, 0, 0, estimate, active).is_ok());
        assert!(check_headroom(&[199, 300], 200, 0, 0, estimate, active).is_err());
        assert!(check_headroom(&[300], 199, 0, 0, estimate, active).is_err());
        assert!(check_headroom(&[], 200, 0, 0, estimate, active).is_err());
        assert!(check_headroom(&[u64::MAX], u64::MAX, u64::MAX, 0, estimate, active).is_err());
    }
    #[test]
    fn reservations_wait_for_active_jobs_and_release_on_drop() {
        use std::{
            sync::{
                atomic::{AtomicBool, Ordering},
                Arc,
            },
            time::Duration,
        };
        let budget = ResourceBudget::default();
        let one = JobResources {
            memory_bytes: 100,
            temporary_bytes: 0,
            output_bytes: 0,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let check = |estimate: JobResources, active: JobResources| {
            if estimate.memory_bytes + active.memory_bytes <= 100 {
                Ok(())
            } else {
                Err(std::io::Error::other("busy"))
            }
        };
        let first = budget.reserve(one, &cancel, check).unwrap();
        let other = budget.clone();
        let flag = cancel.clone();
        let started = Arc::new(AtomicBool::new(false));
        let done = started.clone();
        let worker = std::thread::spawn(move || {
            let _permit = other.reserve(one, &flag, check).unwrap();
            done.store(true, Ordering::SeqCst);
        });
        std::thread::sleep(Duration::from_millis(30));
        assert!(!started.load(Ordering::SeqCst));
        drop(first);
        worker.join().unwrap();
        assert!(started.load(Ordering::SeqCst));
    }
    #[test]
    fn reservation_fails_when_nothing_is_active_and_respects_cancel() {
        use std::sync::atomic::AtomicBool;
        let budget = ResourceBudget::default();
        let resource = JobResources {
            memory_bytes: 1,
            temporary_bytes: 0,
            output_bytes: 0,
        };
        assert!(budget
            .reserve(resource, &AtomicBool::new(false), |_, _| Err(
                std::io::Error::other("full")
            ))
            .is_err());
        assert_eq!(
            budget
                .reserve(resource, &AtomicBool::new(true), |_, _| Ok(()))
                .err()
                .unwrap()
                .kind(),
            std::io::ErrorKind::Interrupted
        );
    }
}
