//! A failed encode may leave an empty or partial JXL. Only handle failures
//! before the caller receives the stage and can start a publication attempt.
use crate::output_transaction::StagedOutput;
use std::io;

pub(crate) fn prepare<T>(
    create: impl FnOnce() -> io::Result<StagedOutput>,
    encode_and_verify: impl FnOnce(&StagedOutput) -> io::Result<T>,
) -> io::Result<(StagedOutput, T)> {
    let stage = create()?;
    match encode_and_verify(&stage) {
        Ok(verified) => Ok((stage, verified)),
        Err(error) => {
            // The callback has dropped all its writer and verification handles.
            // Never apply this cleanup to a commit error or a recovered path.
            #[cfg(windows)]
            if let Err(cleanup) = crate::retry::retry_locked(
                &std::sync::atomic::AtomicBool::new(false),
                || crate::iff_preview_cleanup::remove_owned(&stage, None),
            ) {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "{error}. Could not finish temporary cleanup at {}: {cleanup}",
                        stage.path().display()
                    ),
                ));
            }
            Err(error)
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{fs, sync::atomic::AtomicBool};

    fn fixture() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("jxl-cleanup-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        root
    }

    #[test]
    fn failed_preparation_cleans_empty_and_partial_stages_only() {
        let root = fixture();
        let journal = root.join("journal");
        let source = root.join("source.jpg");
        fs::write(&source, b"untouched").unwrap();
        for partial in [false, true] {
            let result = prepare::<()>(
                || StagedOutput::create(&root, &journal),
                |stage| {
                    if partial {
                        let mut writer = stage.begin_stream(64, &AtomicBool::new(false))?;
                        writer.write_chunk(b"partial", &AtomicBool::new(false))?;
                    }
                    let _verification = stage.capture_after_encoding(&AtomicBool::new(false))?;
                    Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"))
                },
            );
            assert_eq!(result.err().unwrap().kind(), io::ErrorKind::Interrupted);
            assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
            assert_eq!(fs::read_dir(&journal).unwrap().count(), 0);
            assert_eq!(fs::read(&source).unwrap(), b"untouched");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_replacements_and_hard_links() {
        for alias in [false, true] {
            let root = fixture();
            let journal = root.join("journal");
            let other = root.join("other");
            let mut path = std::path::PathBuf::new();
            let result = prepare::<()>(
                || StagedOutput::create(&root, &journal),
                |stage| {
                    path = stage.path().to_owned();
                    fs::write(&path, b"original")?;
                    if alias {
                        fs::hard_link(&path, &other)?;
                    } else {
                        fs::rename(&path, &other)?;
                        fs::write(&path, b"replaced")?;
                    }
                    Err(io::Error::other("verification failed"))
                },
            );
            assert!(result
                .err()
                .unwrap()
                .to_string()
                .contains("temporary cleanup"));
            assert_eq!(fs::read(&other).unwrap(), b"original");
            assert_eq!(
                fs::read(&path).unwrap(),
                if alias { b"original" } else { b"replaced" }.as_slice()
            );
            assert_eq!(fs::read_dir(&journal).unwrap().count(), 1);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn successful_handoff_disables_cleanup() {
        let root = fixture();
        let (stage, ()) = prepare(
            || StagedOutput::create(&root, &root.join("journal")),
            |stage| stage.write_bounded(b"ok", 8, &AtomicBool::new(false)),
        )
        .unwrap();
        let path = stage.path().to_owned();
        let record = stage.journal_path().to_owned();
        drop(stage);
        assert_eq!(fs::read(path).unwrap(), b"ok");
        assert!(record.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
