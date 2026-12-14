//! Conservative output staging foundation.
//!
//! This module only creates a uniquely named temporary file and records its
//! identity. It does not publish, overwrite, remove, or recover files. In
//! particular, a successful validation here is not permission to mutate an
//! output or original: publication still needs handle-based no-clobber and
//! identity-checked cleanup to close Windows path replacement races.
use crate::{
    output_commit::journal_io::LockedDirectory,
    source_identity::{fingerprint, SourceIdentity, SourceSnapshot},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OwnershipRecord {
    version: u8,
    id: String,
    path: PathBuf,
    pid: u32,
    device: String,
    inode: String,
    recorded_at: u64,
}

/// Holds a staged output name only after its ownership record has been synced.
/// Neither this value nor its destructor removes any file.
pub struct StagedOutput {
    record: OwnershipRecord,
    journal_path: PathBuf,
    journal_directory_identity: (String, String),
    journal_record_identity: SourceIdentity,
}

/// Experimental long-lived stage sink. It holds the checked directory and an
/// exclusive identity-bound file handle. It never publishes or removes a file.
/// A failed/cancelled write permanently aborts this writer and retains the stage.
#[cfg(windows)]
pub struct StageWriter {
    file: std::fs::File,
    _directory: LockedDirectory,
    device: String,
    inode: String,
    maximum: u64,
    written: u64,
    aborted: bool,
}

#[cfg(windows)]
impl StageWriter {
    pub fn write_chunk(&mut self, bytes: &[u8], cancel: &AtomicBool) -> io::Result<()> {
        use std::sync::atomic::Ordering;
        if self.aborted {
            return Err(invalid("Stage writer is aborted"));
        }
        if cancel.load(Ordering::Acquire) {
            self.aborted = true;
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Stage write cancelled",
            ));
        }
        if (bytes.len() as u64) > self.maximum.saturating_sub(self.written) {
            self.aborted = true;
            return Err(invalid("Encoded output exceeds stage limit"));
        }
        for chunk in bytes.chunks(64 * 1024) {
            if cancel.load(Ordering::Acquire) {
                self.aborted = true;
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Stage write cancelled; partial stage retained",
                ));
            }
            if let Err(error) = self.file.write_all(chunk) {
                self.aborted = true;
                return Err(error);
            }
            self.written += chunk.len() as u64;
        }
        Ok(())
    }
    pub fn finish(mut self, cancel: &AtomicBool) -> io::Result<()> {
        use std::sync::atomic::Ordering;
        if self.aborted {
            return Err(invalid("Stage writer is aborted"));
        }
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Stage write cancelled",
            ));
        }
        self.file.flush()?;
        self.file.sync_all()?;
        let identity = fingerprint(&self.file, cancel)?;
        if identity.device != self.device
            || identity.inode != self.inode
            || identity.size != self.written
        {
            return Err(invalid("Stage identity or size changed during write"));
        }
        Ok(())
    }
}

impl StagedOutput {
    pub fn create(destination_directory: &Path, journal_directory: &Path) -> io::Result<Self> {
        if !destination_directory.is_absolute() || !journal_directory.is_absolute() {
            return Err(invalid("Output and journal directories must be absolute"));
        }
        // This is not a complete ancestor/reparse-point defense. These checks
        // only reject obvious aliases and cannot authorize publication.
        let destination_meta = fs::symlink_metadata(destination_directory)?;
        if !destination_meta.is_dir() || destination_meta.file_type().is_symlink() {
            return Err(invalid("Output directory must be a real directory"));
        }
        // Keep every existing ancestor locked while creating/opening the
        // app-owned journal. Missing parent chains fail closed.
        let journal_parent = journal_directory
            .parent()
            .ok_or_else(|| invalid("Journal parent missing"))?;
        let _parent_guard = LockedDirectory::open(journal_parent)?;
        match fs::create_dir(journal_directory) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error),
        }
        let journal_guard = LockedDirectory::open(journal_directory)?;
        let journal_directory_identity = journal_guard.identity().clone();
        let id = uuid::Uuid::new_v4().to_string();
        let path = destination_directory.join(format!(".jxl-{id}.tmp.jxl"));
        let journal_path = journal_directory.join(format!("{id}.json"));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        let cancel = AtomicBool::new(false);
        let initial = fingerprint(&file, &cancel).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "Could not identify staged output at {}: {error}",
                    path.display()
                ),
            )
        })?;
        if initial.device == "0" || initial.inode == "0" {
            return Err(invalid(
                "Staged output identity is unavailable; file retained",
            ));
        }
        let recorded_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| invalid("System time is before the Unix epoch"))?
            .as_millis();
        let recorded_at = u64::try_from(recorded_at).map_err(|_| invalid("Invalid system time"))?;
        let record = OwnershipRecord {
            version: 1,
            id,
            path,
            pid: std::process::id(),
            device: initial.device,
            inode: initial.inode,
            recorded_at,
        };
        let bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
        let write_result = (|| {
            let mut journal = journal_guard.create_new(&journal_path)?;
            journal.write_all(&bytes)?;
            journal.sync_all()?;
            fingerprint(&journal, &cancel)
        })();
        let journal_record_identity = write_result.map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "Could not persist staged output ownership; temporary retained at {}: {error}",
                    record.path.display()
                ),
            )
        })?;
        Ok(Self {
            record,
            journal_path,
            journal_directory_identity,
            journal_record_identity,
        })
    }

    pub fn path(&self) -> &Path {
        &self.record.path
    }

    /// Open an exclusive, identity-bound streaming sink. The caller must own
    /// its process lifecycle and choose a validated explicit output limit.
    #[cfg(windows)]
    pub fn begin_stream(&self, maximum: u64, cancel: &AtomicBool) -> io::Result<StageWriter> {
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::atomic::Ordering;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        if maximum == 0 || maximum > (1u64 << 53) - 1 {
            return Err(invalid("Invalid stage limit"));
        }
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Stage write cancelled",
            ));
        }
        let parent = self
            .record
            .path
            .parent()
            .ok_or_else(|| invalid("Missing stage directory"))?;
        let directory = LockedDirectory::open(parent)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&self.record.path)?;
        let identity = fingerprint(&file, cancel)?;
        if identity.device != self.record.device
            || identity.inode != self.record.inode
            || identity.size != 0
        {
            return Err(invalid("Stage was replaced or already written"));
        }
        Ok(StageWriter {
            file,
            _directory: directory,
            device: self.record.device.clone(),
            inode: self.record.inode.clone(),
            maximum,
            written: 0,
            aborted: false,
        })
    }

    /// Write already-bounded encoder output through an exclusive handle after
    /// checking that the path still names the empty stage created by us.
    #[cfg(windows)]
    pub fn write_bounded(
        &self,
        bytes: &[u8],
        max_bytes: usize,
        cancel: &AtomicBool,
    ) -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::atomic::Ordering;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        if max_bytes == 0 || max_bytes > 16 * 1024 * 1024 || bytes.len() > max_bytes {
            return Err(invalid("Encoded output exceeds stage limit"));
        }
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Stage write cancelled",
            ));
        }
        let parent = self
            .record
            .path
            .parent()
            .ok_or_else(|| invalid("Missing stage directory"))?;
        let _guard = LockedDirectory::open(parent)?;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&self.record.path)?;
        let before = fingerprint(&file, cancel)?;
        if before.device != self.record.device
            || before.inode != self.record.inode
            || before.size != 0
        {
            return Err(invalid("Stage was replaced or already written"));
        }
        for chunk in bytes.chunks(64 * 1024) {
            if cancel.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Stage write cancelled; partial stage retained",
                ));
            }
            file.write_all(chunk)?;
        }
        file.sync_all()?;
        let after = fingerprint(&file, cancel)?;
        if after.device != self.record.device
            || after.inode != self.record.inode
            || after.size != bytes.len() as u64
        {
            return Err(invalid("Stage identity or size changed during write"));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    pub fn write_bounded(&self, _: &[u8], _: usize, _: &AtomicBool) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Secure stage writes require Windows",
        ))
    }
    pub fn journal_path(&self) -> &Path {
        &self.journal_path
    }
    pub(crate) fn journal_directory_identity(&self) -> &(String, String) {
        &self.journal_directory_identity
    }
    pub(crate) fn journal_record_identity(&self) -> &SourceIdentity {
        &self.journal_record_identity
    }

    /// Capture the current bytes only if the staged path still resolves to the
    /// file created by this object. Later consumers must revalidate the
    /// snapshot and perform handle-based publication; checking this alone is
    /// deliberately insufficient to authorize a filesystem mutation.
    pub fn capture_after_encoding(&self, cancel: &AtomicBool) -> io::Result<VerifiedStage> {
        let snapshot = SourceSnapshot::capture(&self.record.path, cancel)?;
        if snapshot.identity.device != self.record.device
            || snapshot.identity.inode != self.record.inode
        {
            return Err(invalid("Staged output was replaced; all files retained"));
        }
        Ok(VerifiedStage { snapshot })
    }
}

pub struct VerifiedStage {
    snapshot: SourceSnapshot,
}
impl VerifiedStage {
    pub fn identity(&self) -> &SourceIdentity {
        &self.snapshot.identity
    }
    pub fn assert_unchanged(&self, cancel: &AtomicBool) -> io::Result<()> {
        self.snapshot.assert_unchanged(cancel)
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    fn fixture() -> PathBuf {
        let path = std::env::temp_dir().join(format!("jxl-staging-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        path
    }
    #[cfg(windows)]
    #[test]
    fn bounded_writer_rejects_overflow_cancel_and_replaced_stage() {
        let root = fixture();
        let cancel = AtomicBool::new(false);
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        assert!(stage.write_bounded(b"too long", 3, &cancel).is_err());
        assert_eq!(fs::read(stage.path()).unwrap(), b"");
        cancel.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(
            stage.write_bounded(b"ok", 4, &cancel).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(fs::read(stage.path()).unwrap(), b"");
        cancel.store(false, std::sync::atomic::Ordering::Release);
        let original = root.join("original-stage");
        fs::rename(stage.path(), &original).unwrap();
        fs::write(stage.path(), b"other").unwrap();
        assert!(stage.write_bounded(b"ok", 4, &cancel).is_err());
        assert_eq!(fs::read(stage.path()).unwrap(), b"other");
        assert_eq!(fs::read(&original).unwrap(), b"");
        let good = StagedOutput::create(&root, &root.join("journal")).unwrap();
        good.write_bounded(b"okay", 4, &cancel).unwrap();
        assert_eq!(fs::read(good.path()).unwrap(), b"okay");
        assert!(good.write_bounded(b"no", 4, &cancel).is_err());
        drop((stage, good));
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn streaming_stage_is_exclusive_bounded_and_abort_is_terminal() {
        let root = fixture();
        let cancel = AtomicBool::new(false);
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        assert!(stage.begin_stream(0, &cancel).is_err());
        let mut writer = stage.begin_stream(3, &cancel).unwrap();
        assert!(fs::rename(stage.path(), root.join("stolen")).is_err());
        writer.write_chunk(b"ab", &cancel).unwrap();
        assert!(writer.write_chunk(b"cd", &cancel).is_err());
        assert!(writer.write_chunk(b"c", &cancel).is_err());
        assert!(writer.finish(&cancel).is_err());
        assert_eq!(fs::read(stage.path()).unwrap(), b"ab");
        let cancelled = StagedOutput::create(&root, &root.join("journal")).unwrap();
        let mut writer = cancelled.begin_stream(8, &cancel).unwrap();
        writer.write_chunk(b"ok", &cancel).unwrap();
        cancel.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(
            writer.write_chunk(b"no", &cancel).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        cancel.store(false, std::sync::atomic::Ordering::Release);
        assert!(writer.finish(&cancel).is_err());
        assert_eq!(fs::read(cancelled.path()).unwrap(), b"ok");
        let good = StagedOutput::create(&root, &root.join("journal")).unwrap();
        let mut writer = good.begin_stream(4, &cancel).unwrap();
        writer.write_chunk(b"ab", &cancel).unwrap();
        writer.write_chunk(b"cd", &cancel).unwrap();
        writer.finish(&cancel).unwrap();
        assert_eq!(fs::read(good.path()).unwrap(), b"abcd");
        assert!(good.begin_stream(4, &cancel).is_err());
        let replaced = StagedOutput::create(&root, &root.join("journal")).unwrap();
        fs::rename(replaced.path(), root.join("retained")).unwrap();
        fs::write(replaced.path(), b"other").unwrap();
        assert!(replaced.begin_stream(4, &cancel).is_err());
        assert_eq!(fs::read(replaced.path()).unwrap(), b"other");
        drop((stage, cancelled, good, replaced));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn creates_distinct_temporary_files_and_durable_records() {
        let root = fixture();
        let journal = root.join("journal");
        let first = StagedOutput::create(&root, &journal).unwrap();
        let second = StagedOutput::create(&root, &journal).unwrap();
        assert_ne!(first.path(), second.path());
        let saved: OwnershipRecord =
            serde_json::from_slice(&fs::read(first.journal_path()).unwrap()).unwrap();
        assert_eq!(saved.path, first.path());
        assert_eq!(saved.version, 1);
        assert!(first.path().is_file());
        drop((first, second));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn accepts_encoder_writes_but_rejects_later_changes() {
        let root = fixture();
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        fs::write(stage.path(), b"encoded content").unwrap();
        let cancel = AtomicBool::new(false);
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        assert_eq!(verified.identity().size, 15);
        verified.assert_unchanged(&cancel).unwrap();
        fs::write(stage.path(), b"different").unwrap();
        assert!(verified.assert_unchanged(&cancel).is_err());
        assert_eq!(fs::read(stage.path()).unwrap(), b"different");
        drop(verified);
        drop(stage);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn refuses_replaced_temporary_and_retains_both_files() {
        let root = fixture();
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        let previous = root.join("old-stage");
        fs::rename(stage.path(), &previous).unwrap();
        fs::write(stage.path(), b"other").unwrap();
        assert!(stage
            .capture_after_encoding(&AtomicBool::new(false))
            .is_err());
        assert_eq!(fs::read(stage.path()).unwrap(), b"other");
        assert!(previous.exists());
        assert!(stage.journal_path().exists());
        drop(stage);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_relative_directories_without_creating_files() {
        assert!(StagedOutput::create(Path::new("relative"), Path::new("journal")).is_err());
    }
}
