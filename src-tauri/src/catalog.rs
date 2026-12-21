//! Read-only source discovery. Conversion and original-file mutation are intentionally
//! separate; this module never creates, modifies, moves, or deletes user files.
use crate::input_validation::{self, InputPolicy};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const LIMIT: usize = 10_000;

#[derive(Debug, PartialEq, Eq)]
pub struct SourceFile {
    pub path: PathBuf,
    pub size: u64,
    pub relative_directory: PathBuf,
}
#[derive(Debug)]
pub struct IntakeError {
    pub path: PathBuf,
    pub message: String,
}
#[derive(Debug, Default)]
pub struct IntakeResult {
    pub files: Vec<SourceFile>,
    pub errors: Vec<IntakeError>,
    pub cancelled: bool,
}

fn key(path: &Path) -> String {
    let value = path.to_string_lossy().into_owned();
    if cfg!(windows) {
        value.to_lowercase()
    } else {
        value
    }
}
fn error(result: &mut IntakeResult, path: &Path, message: impl ToString) {
    result.errors.push(IntakeError {
        path: path.to_path_buf(),
        message: message.to_string(),
    });
}

/// Enumerates the paths explicitly granted by the platform's picker or drop event.
/// Callers must authorize each root before calling this function.
#[cfg(test)]
pub fn discover(roots: &[PathBuf], excluded_names: &[String]) -> IntakeResult {
    discover_cancellable(roots, excluded_names, &AtomicBool::new(false))
}

pub fn discover_cancellable(
    roots: &[PathBuf],
    excluded_names: &[String],
    cancel: &AtomicBool,
) -> IntakeResult {
    let mut result = IntakeResult::default();
    let policy = match InputPolicy::new(excluded_names, &[]) {
        Ok(policy) => policy,
        Err(err) => {
            for root in roots {
                error(&mut result, root, &err);
            }
            return result;
        }
    };
    let mut seen = HashSet::new();
    let mut visited = HashSet::new();
    let mut hit_limit = false;
    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            break;
        }
        if let Err(err) = input_validation::check_catalog_components(root) {
            error(&mut result, root, err);
            continue;
        }
        let root_info = match fs::symlink_metadata(root) {
            Ok(info) => info,
            Err(err) => {
                error(&mut result, root, err);
                continue;
            }
        };
        let canonical_root = match fs::canonicalize(root) {
            Ok(path) => path,
            Err(err) => {
                error(&mut result, root, err);
                continue;
            }
        };
        let root_directory = if root_info.is_dir() {
            Some(canonical_root.clone())
        } else {
            None
        };
        let mut pending = vec![(root.clone(), true)];
        while let Some((path, is_root)) = pending.pop() {
            if cancel.load(Ordering::Relaxed) {
                result.cancelled = true;
                break;
            }
            // Advisory discovery check only: handle-based checks must be repeated
            // by any later conversion or original-file operation.
            if let Err(err) = input_validation::check_catalog_components(&path) {
                error(&mut result, &path, err);
                continue;
            }
            let metadata = match fs::symlink_metadata(&path) {
                Ok(info) => info,
                Err(err) => {
                    error(&mut result, &path, err);
                    continue;
                }
            };
            if metadata.is_dir() {
                let canonical = match fs::canonicalize(&path) {
                    Ok(path) => path,
                    Err(err) => {
                        error(&mut result, &path, err);
                        continue;
                    }
                };
                if policy.exclude_directory(&canonical, is_root) {
                    continue;
                }
                if !visited.insert(key(&canonical)) {
                    continue;
                }
                match fs::read_dir(&path) {
                    Ok(entries) => {
                        for entry in entries {
                            if cancel.load(Ordering::Relaxed) {
                                result.cancelled = true;
                                break;
                            }
                            match entry {
                                Ok(entry) => pending.push((entry.path(), false)),
                                Err(err) => error(&mut result, &path, err),
                            }
                        }
                    }
                    Err(err) => error(&mut result, &path, err),
                }
            } else if metadata.is_file() && input_validation::is_supported(&path) {
                let canonical = match fs::canonicalize(&path) {
                    Ok(path) => path,
                    Err(err) => {
                        error(&mut result, &path, err);
                        continue;
                    }
                };
                if policy.exclude_generated(&canonical, is_root) {
                    continue;
                }
                if !seen.insert(key(&canonical)) {
                    continue;
                }
                if result.files.len() >= LIMIT {
                    error(&mut result, &path, "Input limit of 10,000 files reached.");
                    hit_limit = true;
                    break;
                }
                let relative_directory = root_directory
                    .as_ref()
                    .and_then(|root| canonical.parent()?.strip_prefix(root).ok())
                    .unwrap_or_else(|| Path::new(""))
                    .to_path_buf();
                result.files.push(SourceFile {
                    path: canonical,
                    size: metadata.len(),
                    relative_directory,
                });
            }
        }
        if hit_limit || result.cancelled {
            break;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "jxlbc-catalog-test-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn recursively_discovers_and_excludes_generated_directories() {
        let f = Fixture::new();
        fs::create_dir_all(f.0.join("photos")).unwrap();
        fs::create_dir_all(f.0.join("_JXLBC_Output")).unwrap();
        fs::write(f.0.join("photos/a.JPG"), b"a").unwrap();
        fs::write(f.0.join("_JXLBC_Output/out.jxl"), b"b").unwrap();
        fs::write(f.0.join("ignore.txt"), b"c").unwrap();
        let result = discover(&[f.0.clone()], &["_jxlbc_output".into()]);
        assert!(result.errors.is_empty());
        assert_eq!(result.files.len(), 1);
        assert_eq!(result.files[0].relative_directory, PathBuf::from("photos"));
    }
    #[test]
    fn cancelled_scan_returns_without_inspecting_the_root() {
        let cancel = AtomicBool::new(true);
        let result = discover_cancellable(&[PathBuf::from("missing")], &[], &cancel);
        assert!(result.cancelled);
        assert!(result.files.is_empty());
        assert!(result.errors.is_empty());
    }
    #[test]
    fn unreadable_or_invalid_roots_do_not_discard_good_files_and_duplicates() {
        let f = Fixture::new();
        let file = f.0.join("image.exr");
        fs::write(&file, b"x").unwrap();
        let result = discover(
            &[
                PathBuf::from("relative"),
                f.0.join("missing"),
                file.clone(),
                file,
            ],
            &[],
        );
        assert_eq!(result.files.len(), 1);
        assert_eq!(result.errors.len(), 2);
    }
    #[test]
    fn excludes_default_generated_folders_but_not_explicit_roots() {
        let f = Fixture::new();
        let generated = f.0.join("_JXLBC_Output");
        fs::create_dir(&generated).unwrap();
        fs::write(generated.join("out.jxl"), b"b").unwrap();
        fs::write(f.0.join("input.jpg"), b"a").unwrap();
        let scanned = discover(&[f.0.clone()], &[]);
        assert_eq!(scanned.files.len(), 1);
        assert_eq!(scanned.files[0].path.file_name().unwrap(), "input.jpg");
        let explicit = discover(&[generated], &[]);
        assert_eq!(explicit.files.len(), 1);
        assert_eq!(explicit.files[0].path.file_name().unwrap(), "out.jxl");
    }
    #[cfg(windows)]
    #[test]
    fn rejects_junctions_and_their_descendants_without_losing_good_files() {
        let f = Fixture::new();
        let actual = f.0.join("actual");
        let junction = f.0.join("junction");
        fs::create_dir(&actual).unwrap();
        fs::write(actual.join("inside.jpg"), b"a").unwrap();
        fs::write(f.0.join("good.png"), b"b").unwrap();
        let output = std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(&actual)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result = discover(&[junction.join("inside.jpg"), f.0.clone()], &[]);
        assert_eq!(result.files.len(), 2);
        assert!(result.errors.len() >= 2);
        assert!(result.errors.iter().any(|e| e.path == junction));
        assert!(result
            .errors
            .iter()
            .any(|e| e.path == junction.join("inside.jpg")));
        fs::remove_dir(junction).unwrap();
    }
}
