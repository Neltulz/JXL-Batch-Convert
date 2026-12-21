//! User-scoped, integrity-protected evidence. Ordinary journals are never retry
//! authority. A pending plan, interrupted claim or completed action is inert.
mod inventory;
mod outcomes;
pub(crate) use outcomes::{save_outcome, Outcomes};
mod protection;
use crate::{
    original_action_retry::{RetryEntry, RetryIntent, RetryReceipt, RetryReview},
    original_protection_evidence::{AutomaticReceipt, VerifiedKind},
    output_commit::{journal_io::LockedDirectory, CommitIntent, CommitReceipt},
    source_identity::SourceIdentity,
};
pub(crate) use inventory::{interruption_key, list};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const LIMIT: u64 = 256 * 1024;
fn invalid() -> io::Error {
    io::Error::other("Original action evidence is unavailable or changed. Review recovery records.")
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
enum Action {
    Move {
        destination: PathBuf,
        prepare_subfolder: bool,
    },
    Recycle,
    Delete,
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    failed_before_mutation: bool,
    id: String,
    file_id: String,
    source: PathBuf,
    output: PathBuf,
    original: SourceIdentity,
    published: SourceIdentity,
    stage: SourceIdentity,
    verification: Option<VerifiedKind>,
    action: Action,
    keep_if_not_smaller: bool,
}
pub(crate) struct Authenticated(Record);
impl Authenticated {
    pub fn id(&self) -> &str {
        &self.0.id
    }
    pub fn verification(&self) -> Option<VerifiedKind> {
        self.0.verification
    }
    pub fn matches(&self, intent: &CommitIntent, output: &SourceIdentity) -> bool {
        let r = &self.0;
        intent.id == r.id
            && intent.source == r.source
            && intent.destination == r.output
            && intent.source_identity == r.original
            && intent.stage_identity == r.stage
            && output == &r.published
    }
}
pub fn id(receipt: &CommitReceipt) -> io::Result<&str> {
    publication_id(&receipt.intent_path)
}
pub(crate) fn publication_id(intent: &std::path::Path) -> io::Result<&str> {
    intent.file_name()
        .and_then(|v| v.to_str())
        .and_then(|v| v.strip_suffix(".intent.json"))
        .filter(|v| canonical(v))
        .ok_or_else(invalid)
}
fn canonical(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id)
}
fn directory(journal: &Path) -> PathBuf {
    journal.join("original-retries")
}
fn write(
    file_id: &str,
    commit: &CommitReceipt,
    verification: Option<VerifiedKind>,
    intent: &RetryIntent,
    keep: bool,
    failed: bool,
) -> io::Result<()> {
    if !canonical(file_id) || commit.mutation_possible.load(Ordering::Acquire) {
        return Err(invalid());
    }
    let key = id(commit)?;
    let journal = commit.intent_path.parent().ok_or_else(invalid)?;
    let _root = LockedDirectory::open(journal)?;
    let path = directory(journal);
    if !path.try_exists()? {
        fs::create_dir(&path)?;
    }
    let dir = LockedDirectory::open(&path)?;
    let record = Record {
        version: 1,
        failed_before_mutation: failed,
        id: key.into(),
        file_id: file_id.into(),
        source: commit.source_path().to_owned(),
        output: commit.destination.clone(),
        original: commit.source_identity().clone(),
        published: commit.output_identity().clone(),
        stage: commit.stage_identity().clone(),
        verification,
        action: match intent {
            RetryIntent::Move {
                destination,
                prepare_subfolder,
            } => Action::Move {
                destination: destination.clone(),
                prepare_subfolder: *prepare_subfolder,
            },
            RetryIntent::Recycle { .. } => Action::Recycle,
            RetryIntent::Delete => Action::Delete,
        },
        keep_if_not_smaller: keep,
    };
    let suffix = if failed { "retry" } else { "plan" };
    write_sealed(dir, path, key, suffix, &record)
}

fn write_sealed(
    dir: LockedDirectory,
    path: PathBuf,
    key: &str,
    suffix: &str,
    record: &impl Serialize,
) -> io::Result<()> {
    let bytes = protection::seal(serde_json::to_vec(record).map_err(io::Error::other)?)?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid());
    }
    // Never expose a partially written failure as an actionable record.
    let temporary = format!("{}.tmp", uuid::Uuid::new_v4());
    let mut f = dir.create_new(&path.join(format!("{key}.{temporary}")))?;
    f.write_all(&bytes)?;
    f.sync_all()?;
    drop(f);
    Claim {
        _dir: dir,
        path,
        key: key.into(),
    }
    .transition(&temporary, suffix)
}

pub fn plan(
    file_id: &str,
    commit: &CommitReceipt,
    verification: Option<VerifiedKind>,
    intent: &RetryIntent,
    keep: bool,
) -> io::Result<()> {
    write(file_id, commit, verification, intent, keep, false)
}
// A missing completion after an initial attempt is deliberately review-only.
pub fn close_plan(commit: &CommitReceipt) -> io::Result<()> {
    let path = directory(commit.intent_path.parent().ok_or_else(invalid)?);
    Claim {
        _dir: LockedDirectory::open(&path)?,
        path,
        key: id(commit)?.into(),
    }
    .transition("plan", "complete")
}
pub fn save(file_id: &str, entry: &RetryEntry) -> io::Result<()> {
    entry.validate_intent()?;
    let kind = match &entry.receipt {
        RetryReceipt::Verified(v) => Some(v.verification()),
        _ => None,
    };
    write(
        file_id,
        entry.receipt.commit(),
        kind,
        &entry.intent,
        entry.keep_if_not_smaller,
        true,
    )
}

pub struct Saved {
    proof: Authenticated,
    pub entry: RetryEntry,
}
impl Saved {
    /// Parsing storage only ever yields a general publication receipt. Removal
    /// needs a new, independently decoded preservation check after confirmation.
    pub fn authorize(mut self, decoder: &Path, cancel: &AtomicBool) -> io::Result<Self> {
        self.entry.check_files(cancel)?;
        if !matches!(self.entry.intent, RetryIntent::Move { .. }) {
            let RetryReceipt::Published(commit) = self.entry.receipt else {
                return Err(invalid());
            };
            self.entry.receipt = RetryReceipt::Verified(AutomaticReceipt::for_retry(
                commit,
                &self.proof,
                decoder,
                cancel,
            )?);
        }
        self.entry.validate_intent()?;
        Ok(self)
    }
    pub fn file_id(&self) -> &str {
        &self.proof.0.file_id
    }
    pub fn review(&self) -> RetryReview {
        let mut review = self.entry.review(self.file_id());
        review.id = self.proof.id().into();
        review.retry_storage = Some("restored");
        review
    }
    /// Re-read after native confirmation under the admission lease. Claim before
    /// any mutation. A crash or ambiguous outcome deliberately strands the claim.
    pub fn claim(&self, journal: &Path) -> io::Result<Claim> {
        let key = self.proof.id();
        let path = directory(journal);
        let dir = LockedDirectory::open(&path)?;
        if read(&dir, &path, key)?.0 != self.proof.0 {
            return Err(invalid());
        }
        // Confirmation may have been open while the publication journal changed.
        CommitReceipt::for_retry(&self.proof, journal)?;
        let claim = Claim {
            _dir: dir,
            path,
            key: key.into(),
        };
        claim.transition("retry", "claimed")?;
        Ok(claim)
    }
}
pub struct Claim {
    _dir: LockedDirectory,
    path: PathBuf,
    key: String,
}
impl Claim {
    fn transition(&self, from: &str, to: &str) -> io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
        let wide = |suffix: &str| {
            self.path
                .join(format!("{}.{suffix}", self.key))
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        // Same directory, no replacement and no copy fallback.
        if unsafe {
            MoveFileExW(
                wide(from).as_ptr(),
                wide(to).as_ptr(),
                MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    pub fn finish(self, success: bool, receipt: &CommitReceipt) -> io::Result<()> {
        if success {
            self.transition("claimed", "complete")
        } else if !receipt.mutation_possible.load(Ordering::Acquire) {
            self.transition("claimed", "retry")
        } else {
            Ok(())
        }
    }
}
fn check_unclaimed(path: &Path, key: &str) -> io::Result<()> {
    if !canonical(key) {
        return Err(invalid());
    }
    for suffix in ["claimed", "complete", "outcome"] {
        if path.join(format!("{key}.{suffix}")).try_exists()? {
            return Err(invalid());
        }
    }
    Ok(())
}
/// For status reporting under admission only. File presence never authorizes a move.
pub(crate) fn still_pending(journal: &Path, key: &str) -> io::Result<bool> {
    let path = directory(journal);
    let _dir = LockedDirectory::open(&path)?;
    check_unclaimed(&path, key)?;
    path.join(format!("{key}.retry")).try_exists()
}
fn read(dir: &LockedDirectory, path: &Path, key: &str) -> io::Result<Authenticated> {
    check_unclaimed(path, key)?;
    read_evidence(dir, path, key, "retry")
}
fn read_evidence(
    dir: &LockedDirectory,
    path: &Path,
    key: &str,
    phase: &str,
) -> io::Result<Authenticated> {
    if !canonical(key) {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    dir.read_locked(&path.join(format!("{key}.{phase}")))?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT || bytes.is_empty() {
        return Err(invalid());
    }
    let r: Record = serde_json::from_slice(&protection::open(bytes)?).map_err(|_| invalid())?;
    if r.version != 1
        || r.failed_before_mutation != (phase != "plan")
        || r.id != key
        || !canonical(&r.file_id)
    {
        return Err(invalid());
    }
    Ok(Authenticated(r))
}
pub fn load(journal: &Path, key: &str, decoder: &Path) -> io::Result<Saved> {
    let path = directory(journal);
    let proof = read(&LockedDirectory::open(&path)?, &path, key)?;
    let commit = CommitReceipt::for_retry(&proof, journal)?;
    if proof.verification().is_none() && !matches!(proof.0.action, Action::Move { .. }) {
        return Err(invalid());
    }
    let receipt = RetryReceipt::Published(commit);
    let intent = match &proof.0.action {
        Action::Move {
            destination,
            prepare_subfolder,
        } => RetryIntent::Move {
            destination: destination.clone(),
            prepare_subfolder: *prepare_subfolder,
        },
        Action::Delete => RetryIntent::Delete,
        Action::Recycle => RetryIntent::Recycle {
            decoder: decoder.to_owned(),
        },
    };
    let entry = RetryEntry {
        receipt,
        intent,
        keep_if_not_smaller: proof.0.keep_if_not_smaller,
        durable: true,
    };
    Ok(Saved { proof, entry })
}
