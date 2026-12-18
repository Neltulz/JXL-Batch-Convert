//! Only a live, backend-planned job can replace a particular existing JXL.
//! Never reconstruct replacement authority from a checkpoint or renderer path.
use crate::source_identity::{SourceIdentity, SourceSnapshot};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
};

pub(crate) struct Replacement {
    pub identity: SourceIdentity,
    pub backup: PathBuf,
    pub overwrite: bool,
}

pub(crate) type Job = Arc<HashMap<PathBuf, Replacement>>;
pub(crate) type Plans = HashMap<String, Job>;

#[derive(Default)]
pub(crate) struct Planner(Vec<(String, PathBuf, SourceIdentity)>);

impl Planner {
    pub fn capture(&mut self, id: &str, path: &Path, cancel: &AtomicBool) -> io::Result<()> {
        match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
            Ok(_) => (),
        }
        let old = SourceSnapshot::capture_output(path, cancel)?;
        self.0.push((id.to_owned(), path.to_owned(), old.identity));
        Ok(())
    }

    // Reserve backups only after every primary and fallback name is known.
    pub fn finish(self, reserved: &mut HashSet<String>, overwrite: bool) -> io::Result<Plans> {
        let mut jobs = Plans::new();
        for (id, path, identity) in self.0 {
            let base = path.with_extension("old.jxl");
            let backup = crate::mixed_output_plan::choose(&base, true, reserved)?;
            let job = jobs.entry(id).or_default();
            Arc::get_mut(job).unwrap().insert(
                path,
                Replacement {
                    identity,
                    backup,
                    overwrite,
                },
            );
        }
        Ok(jobs)
    }
}

// Each poll is synchronous. Bind only for that poll, including when a different
// worker resumes publication. Outside the scope all encoders are no-clobber.
thread_local! {
    static CURRENT: RefCell<Option<Job>> = const { RefCell::new(None) };
}

pub(crate) fn scoped<T>(job: Option<&Job>, work: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            CURRENT.with(|v| v.take());
        }
    }
    CURRENT.with(|v| {
        assert!(v.borrow().is_none());
        v.replace(job.cloned());
    });
    let _reset = Reset;
    work()
}

pub(crate) fn current() -> Option<Job> {
    CURRENT.with(|v| v.borrow().clone())
}

pub(crate) fn should_skip(path: &Path) -> io::Result<bool> {
    if current().is_some_and(|job| job.contains_key(path)) {
        return Ok(false);
    }
    path.try_exists()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{output_publish::publish_planned, output_transaction::StagedOutput};
    use std::fs;

    #[test]
    fn collision_policies_preserve_raced_files_and_verify_before_replacing() {
        for overwrite in [false, true] {
            for case in [
                "success", "changed", "late", "backup", "stage", "cancel", "alias", "locked",
            ] {
                let root =
                    std::env::temp_dir().join(format!("jxl-collision-{}", uuid::Uuid::new_v4()));
                fs::create_dir(&root).unwrap();
                let cancel = AtomicBool::new(false);
                let destination = root.join("photo.jxl");
                let backup = root.join("photo.old (2).jxl");
                fs::write(root.join("photo.old.jxl"), b"existing backup").unwrap();
                let mut reserved = HashSet::from([root
                    .join("photo.old (1).jxl")
                    .to_string_lossy()
                    .to_lowercase()]);
                if case != "late" {
                    fs::write(&destination, b"old").unwrap();
                }
                let mut planner = Planner::default();
                planner.capture("id", &destination, &cancel).unwrap();
                let plans = planner.finish(&mut reserved, overwrite).unwrap();
                let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
                fs::write(stage.path(), b"new").unwrap();
                let identity = stage
                    .capture_after_encoding(&cancel)
                    .unwrap()
                    .identity()
                    .clone();
                let mut guard = None;
                match case {
                    "changed" | "late" => fs::write(&destination, b"external").unwrap(),
                    "backup" => fs::write(&backup, b"external").unwrap(),
                    "stage" => fs::write(stage.path(), b"tampered").unwrap(),
                    "cancel" => cancel.store(true, std::sync::atomic::Ordering::Relaxed),
                    "alias" => fs::hard_link(&destination, root.join("alias.png")).unwrap(),
                    "locked" => guard = Some(fs::File::open(&destination).unwrap()),
                    _ => (),
                }
                let result = scoped(plans.get("id"), || {
                    publish_planned(&stage, &identity, &destination, &cancel)
                });
                drop(guard);
                assert_eq!(result.is_ok(), case == "success", "{case}: {result:?}");
                assert_eq!(stage.path().exists(), case != "success");
                assert_eq!(
                    fs::read_to_string(&destination).unwrap(),
                    match case {
                        "success" => "new",
                        "changed" | "late" => "external",
                        _ => "old",
                    }
                );
                assert_eq!(
                    fs::read_to_string(&backup).ok().as_deref(),
                    match case {
                        "success" if !overwrite => Some("old"),
                        "backup" => Some("external"),
                        _ => None,
                    }
                );
                assert_eq!(
                    fs::read(root.join("photo.old.jxl")).unwrap(),
                    b"existing backup"
                );
                assert!(current().is_none());
                fs::remove_dir_all(root).unwrap();
            }
        }
    }
}
