//! Private experimental archive publication. Archive verification is not
//! authority to alter an original; this module never mutates the source.
//!
//! Archive preparation revalidates source and scratch identities, copies into
//! an app-owned same-directory stage under exclusive handles, and independently
//! re-verifies that stage. No-clobber publication has a synced intent and
//! review-only recovery, but directory power-loss durability, copy cancellation,
//! and resource accounting remain unresolved; this must not be exposed to IPC.
use crate::archive_create::StagedArchive;
#[cfg(windows)]
use crate::archive_verify_stream;
use crate::{
    output_commit::journal_io::LockedDirectory,
    output_publish::publish_archive_no_clobber,
    output_transaction::{StagedOutput, VerifiedStage},
    source_identity::{fingerprint, same_verified_output, SourceIdentity, SourceSnapshot},
};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// An independently reverified destination-directory stage. This is not yet
/// publishable or authorization to alter an original.
pub struct PreparedArchive {
    pub stage: StagedOutput,
    pub verified: VerifiedStage,
    source_path: PathBuf,
    source_snapshot: SourceSnapshot,
}

fn copy_bounded<R: Read, W: Write, P: FnMut() -> io::Result<()>>(
    input: &mut R,
    output: &mut W,
    size: u64,
    cancel: &AtomicBool,
    deadline: Instant,
    mut probe: P,
) -> io::Result<()> {
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut copied = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Archive copy cancelled; original and scratch retained",
            ));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Archive copy timed out; original and scratch retained",
            ));
        }
        probe()?;
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        copied = copied
            .checked_add(count as u64)
            .ok_or_else(|| io::Error::other("Archive copy size overflow"))?;
        if copied > size {
            return Err(io::Error::other("Archive grew during copy; files retained"));
        }
        output.write_all(&buffer[..count])?;
    }
    if copied != size {
        return Err(io::Error::other(
            "Archive size changed during copy; files retained",
        ));
    }
    Ok(())
}

#[cfg(windows)]
pub fn prepare_archive(
    source: &Path,
    archive: &StagedArchive,
    destination_directory: &Path,
    journal_directory: &Path,
    scratch_root: &Path,
    seven_zip: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<PreparedArchive> {
    prepare_archive_with_reserves(
        source,
        archive,
        destination_directory,
        journal_directory,
        scratch_root,
        seven_zip,
        cancel,
        timeout,
        crate::resource_monitor::ResourceReserves::default(),
    )
}

#[cfg(windows)]
pub fn prepare_archive_with_reserves(
    source: &Path,
    archive: &StagedArchive,
    destination_directory: &Path,
    journal_directory: &Path,
    scratch_root: &Path,
    seven_zip: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
    reserves: crate::resource_monitor::ResourceReserves,
) -> io::Result<PreparedArchive> {
    use std::{
        fs::OpenOptions,
        io::{Seek, Write},
        os::windows::fs::OpenOptionsExt,
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid timeout"))?;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "Archive preparation timed out"))
    };
    let original = SourceSnapshot::capture(source, cancel)?;
    let archived = SourceSnapshot::capture(&archive.archive, cancel)?;
    let estimate = crate::resource_estimate::JobResources {
        memory_bytes: 1024 * 1024,
        temporary_bytes: original.identity.size,
        output_bytes: archived.identity.size,
    };
    let zero = crate::resource_estimate::JobResources {
        memory_bytes: 0,
        temporary_bytes: 0,
        output_bytes: 0,
    };
    crate::resource_monitor::probe_resources(
        destination_directory,
        scratch_root,
        estimate,
        zero,
        reserves,
    )?;
    archive_verify_stream::verify_with_preview(
        &archive.archive,
        source,
        archive.preview.as_deref(),
        seven_zip,
        cancel,
        remaining()?,
    )?;
    original.assert_unchanged(cancel)?;
    archived.assert_unchanged(cancel)?;
    let expected_archive = archived.identity.clone();
    drop(archived);
    let stage = StagedOutput::create(destination_directory, journal_directory)?;
    let initial = stage.capture_after_encoding(cancel)?;
    let expected_stage = initial.identity().clone();
    drop(initial);
    let mut input = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&archive.archive)?;
    let mut output = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(stage.path())?;
    if fingerprint(&input, cancel)? != expected_archive
        || fingerprint(&output, cancel)? != expected_stage
        || expected_stage.size != 0
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Archive staging identity changed; all files retained",
        ));
    }
    input.rewind()?;
    output.rewind()?;
    copy_bounded(
        &mut input,
        &mut output,
        expected_archive.size,
        cancel,
        deadline,
        || {
            crate::resource_monitor::live_probe(
                &[destination_directory.to_owned(), scratch_root.to_owned()],
                reserves,
            )
        },
    )?;
    output.flush()?;
    output.sync_all()?;
    if fingerprint(&input, cancel)? != expected_archive {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Archive changed while copying; files retained",
        ));
    }
    drop(output);
    drop(input);
    let verified = stage.capture_after_encoding(cancel)?;
    let verification_estimate = crate::resource_estimate::JobResources {
        memory_bytes: 1024 * 1024,
        temporary_bytes: original.identity.size,
        output_bytes: 0,
    };
    crate::resource_monitor::probe_resources(
        destination_directory,
        scratch_root,
        verification_estimate,
        zero,
        reserves,
    )?;
    archive_verify_stream::verify_with_preview(
        stage.path(),
        source,
        archive.preview.as_deref(),
        seven_zip,
        cancel,
        remaining()?,
    )?;
    verified.assert_unchanged(cancel)?;
    original.assert_unchanged(cancel)?;
    Ok(PreparedArchive {
        stage,
        verified,
        source_path: source.to_owned(),
        source_snapshot: original,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveRecord {
    pub version: u8,
    pub id: String,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub stage: PathBuf,
    pub source_identity: SourceIdentity,
    pub stage_identity: SourceIdentity,
    pub phase: String,
}
/// Private transaction; no original is moved/deleted. Record files are never
/// authority and directory power-loss durability is not yet guaranteed.
pub fn publish_archive(
    prepared: PreparedArchive,
    destination: &Path,
    cancel: &AtomicBool,
) -> io::Result<PathBuf> {
    publish_with_hook(prepared, destination, cancel, |_| Ok(()))
}
fn publish_with_hook<F: FnMut(bool) -> io::Result<()>>(
    prepared: PreparedArchive,
    destination: &Path,
    cancel: &AtomicBool,
    mut hook: F,
) -> io::Result<PathBuf> {
    let PreparedArchive {
        stage,
        verified,
        source_path,
        source_snapshot,
    } = prepared;
    source_snapshot.assert_unchanged(cancel)?;
    verified.assert_unchanged(cancel)?;
    let identity = verified.identity().clone();
    let directory = stage
        .journal_path()
        .parent()
        .ok_or_else(|| io::Error::other("Missing archive journal"))?;
    let journal = LockedDirectory::open(directory)?;
    if journal.identity() != stage.journal_directory_identity() {
        return Err(io::Error::other("Archive journal directory changed"));
    }
    let ownership = journal.read_locked(stage.journal_path())?;
    if fingerprint(&ownership, cancel)? != *stage.journal_record_identity() {
        return Err(io::Error::other("Archive ownership record changed"));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let mut record = ArchiveRecord {
        version: 1,
        id: id.clone(),
        source: source_path,
        destination: destination.to_owned(),
        stage: stage.path().to_owned(),
        source_identity: source_snapshot.identity.clone(),
        stage_identity: identity,
        phase: "intent".into(),
    };
    let intent_path = directory.join(format!("{id}.archive-intent.json"));
    let mut intent = journal.create_new(&intent_path)?;
    intent.write_all(&serde_json::to_vec(&record).map_err(io::Error::other)?)?;
    intent.sync_all()?;
    hook(false)?;
    source_snapshot.assert_unchanged(cancel)?;
    drop(verified);
    publish_archive_no_clobber(&stage, &record.stage_identity, destination, cancel).map_err(
        |e| {
            io::Error::new(
                e.kind(),
                format!(
                    "Archive publication uncertain; review {}: {e}",
                    intent_path.display()
                ),
            )
        },
    )?;
    hook(true).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "Archive may be published; review {}: {e}",
                intent_path.display()
            ),
        )
    })?;
    source_snapshot.assert_unchanged(cancel)?;
    let committed = SourceSnapshot::capture(destination, cancel)?;
    if !same_verified_output(&record.stage_identity, &committed.identity) {
        return Err(io::Error::other(
            "Archive changed after publication; original retained for review",
        ));
    }
    committed.assert_unchanged(cancel)?;
    record.phase = "complete".into();
    let completion_path = directory.join(format!("{id}.archive-complete.json"));
    let completion = (|| -> io::Result<()> {
        let mut file = journal.create_new(&completion_path)?;
        file.write_all(&serde_json::to_vec(&record).map_err(io::Error::other)?)?;
        file.sync_all()
    })();
    completion.map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "Archive published but completion record failed; review {}: {e}",
                intent_path.display()
            ),
        )
    })?;
    Ok(intent_path)
}
/// Bounded, read-only review. Its returned contents are untrusted and never
/// authorize source actions or automatic replay.
pub fn review_archive_intent(path: &Path) -> io::Result<ArchiveRecord> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing journal"))?;
    let journal = LockedDirectory::open(parent)?;
    let file = journal.read_locked(path)?;
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(io::Error::other("Archive record too large"));
    }
    let record: ArchiveRecord =
        serde_json::from_slice(&bytes).map_err(|_| io::Error::other("Invalid archive record"))?;
    if record.version != 1
        || record.phase != "intent"
        || !uuid::Uuid::parse_str(&record.id).is_ok_and(|v| v.to_string() == record.id)
        || path.file_name().and_then(|n| n.to_str())
            != Some(format!("{}.archive-intent.json", record.id).as_str())
        || !record.source.is_absolute()
        || !record.destination.is_absolute()
        || !record.stage.is_absolute()
        || record.stage.parent() != record.destination.parent()
    {
        return Err(io::Error::other("Invalid archive intent"));
    }
    Ok(record)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn bounded_copy_stops_on_cancel_reserve_failure_or_size_change() {
        struct CancellingReader<'a> {
            cancel: &'a AtomicBool,
            first: bool,
        }
        impl Read for CancellingReader<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if self.first {
                    self.first = false;
                    self.cancel.store(true, Ordering::Relaxed);
                    out[0] = 42;
                    Ok(1)
                } else {
                    Ok(0)
                }
            }
        }
        let cancel = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut output = Vec::new();
        assert_eq!(
            copy_bounded(
                &mut CancellingReader {
                    cancel: &cancel,
                    first: true
                },
                &mut output,
                2,
                &cancel,
                deadline,
                || Ok(())
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::Interrupted
        );
        let cancel = AtomicBool::new(false);
        let mut reads = 0;
        assert!(copy_bounded(
            &mut &b"abc"[..],
            &mut Vec::new(),
            3,
            &cancel,
            deadline,
            || {
                reads += 1;
                if reads == 2 {
                    Err(io::Error::other("disk reserve"))
                } else {
                    Ok(())
                }
            }
        )
        .is_err());
        assert!(copy_bounded(
            &mut &b"abc"[..],
            &mut Vec::new(),
            2,
            &cancel,
            deadline,
            || Ok(())
        )
        .is_err());
        assert!(copy_bounded(
            &mut &b"abc"[..],
            &mut Vec::new(),
            4,
            &cancel,
            deadline,
            || Ok(())
        )
        .is_err());
    }
    #[test]
    fn malformed_review_record_does_not_touch_files() {
        let root =
            std::env::temp_dir().join(format!("jxl-archive-publish-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let archive = root.join("scratch.7z");
        let destination = root.join("existing.7z");
        fs::write(&source, b"original").unwrap();
        fs::write(&archive, b"archive").unwrap();
        fs::write(&destination, b"existing").unwrap();
        let bad = root.join("bad.archive-intent.json");
        fs::write(&bad, b"{}").unwrap();
        assert!(review_archive_intent(&bad).is_err());
        assert_eq!(fs::read(source).unwrap(), b"original");
        assert_eq!(fs::read(archive).unwrap(), b"archive");
        assert_eq!(fs::read(destination).unwrap(), b"existing");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn stages_and_reverifies_real_archive_in_destination_directory() {
        use crate::archive_create::{create_archive, Compression};
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/7za.exe");
        if !tool.is_file() {
            return;
        }
        let root =
            std::env::temp_dir().join(format!("jxl-archive-publish-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"original fixture").unwrap();
        let cancel = AtomicBool::new(false);
        let archive = create_archive(
            &source,
            &tool,
            &root,
            Compression::Fast,
            1,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let prepared = prepare_archive(
            &source,
            &archive,
            &root,
            &root.join("journal"),
            &root,
            &tool,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(prepared.stage.path().parent(), Some(root.as_path()));
        prepared.verified.assert_unchanged(&cancel).unwrap();
        assert_eq!(fs::read(&source).unwrap(), b"original fixture");
        assert!(archive.archive.exists());
        let destination = root.join("archived.7z");
        let intent = publish_archive(prepared, &destination, &cancel).unwrap();
        let review = review_archive_intent(&intent).unwrap();
        assert_eq!(review.source, source);
        assert!(destination.exists());
        assert_eq!(fs::read(&source).unwrap(), b"original fixture");
        drop(archive);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn collision_and_post_publish_interruption_retain_original_for_review() {
        use crate::archive_create::{create_archive, Compression};
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/7za.exe");
        if !tool.is_file() {
            return;
        }
        let root =
            std::env::temp_dir().join(format!("jxl-archive-publish-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"original fixture").unwrap();
        let cancel = AtomicBool::new(false);
        let archive = create_archive(
            &source,
            &tool,
            &root,
            Compression::Fast,
            1,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let prepare = || {
            prepare_archive(
                &source,
                &archive,
                &root,
                &root.join("journal"),
                &root,
                &tool,
                &cancel,
                Duration::from_secs(30),
            )
            .unwrap()
        };
        let occupied = root.join("occupied.7z");
        fs::write(&occupied, b"existing").unwrap();
        assert!(publish_archive(prepare(), &occupied, &cancel).is_err());
        assert_eq!(fs::read(&occupied).unwrap(), b"existing");
        assert_eq!(fs::read(&source).unwrap(), b"original fixture");
        let before = root.join("before.7z");
        assert!(
            publish_with_hook(prepare(), &before, &cancel, |published| if !published {
                Err(io::Error::other("simulated pre-publication interruption"))
            } else {
                Ok(())
            })
            .is_err()
        );
        assert!(!before.exists());
        let destination = root.join("result.7z");
        assert!(
            publish_with_hook(prepare(), &destination, &cancel, |published| if published {
                Err(io::Error::other("simulated interruption"))
            } else {
                Ok(())
            })
            .is_err()
        );
        assert!(destination.exists());
        assert_eq!(fs::read(&source).unwrap(), b"original fixture");
        let reviews = fs::read_dir(root.join("journal"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|v| {
                v.file_name()
                    .to_string_lossy()
                    .ends_with(".archive-intent.json")
            })
            .count();
        assert_eq!(reviews, 3);
        drop(archive);
        fs::remove_dir_all(root).unwrap();
    }
}
