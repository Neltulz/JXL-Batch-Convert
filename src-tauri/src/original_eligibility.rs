//! Private, read-only original-action eligibility. No mutation or IPC.
//! General commit receipts support configured protected moves. Automatic
//! deletion and recycling additionally require reconstruction or exact image preservation.
//! Manual actions need separate per-file approval. Recovery records never
//! authorize an action. Windows read pins do not exclude
//! pre-existing writable memory mappings. This object itself never grants a
//! filesystem operation and cannot be substituted for the move transaction.
//! Classifying a file as unprotected later requires independently inspected
//! content/metadata bound to the held source identity, actual encoding and
//! output precision/color/alpha evidence bound to the held output identity,
//! and a reviewed policy bound to the same conversion. Missing evidence must
//! continue to take the protected path.
use crate::{
    original_move::Action,
    original_protection::{self, OutputBitDepth, ProtectionSettings},
    output_commit::CommitReceipt,
    source_identity::{same_verified_output, ReadPin, SourceIdentity, SourceSnapshot},
};
use std::{io, path::PathBuf, sync::atomic::AtomicBool};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provenance {
    VerifiedOutputPixelSemanticsUnspecified,
}
#[derive(Debug, Clone, Copy)]
pub struct Policy {
    pub action: Action,
    pub keep_if_not_smaller: bool,
}
/// Session-local indication of an explicit review decision, tied to this exact
/// conversion and action. This does not perform a confirmation dialog itself.
pub struct ReviewApproval {
    source: SourceIdentity,
    output: SourceIdentity,
    source_path: PathBuf,
    output_path: PathBuf,
    action: Action,
    destination: Option<PathBuf>,
}
impl ReviewApproval {
    pub fn acknowledge(
        receipt: &CommitReceipt,
        action: Action,
        explicitly_confirmed: bool,
    ) -> io::Result<Self> {
        if !explicitly_confirmed || matches!(action, Action::Keep | Action::Move | Action::Recycle)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Explicit per-file action approval required",
            ));
        }
        Ok(Self {
            source: receipt.source_identity().clone(),
            output: receipt.output_identity().clone(),
            source_path: receipt.source_path().to_owned(),
            output_path: receipt.destination.clone(),
            action,
            destination: None,
        })
    }
    /// Recycle approval binds the exact app-owned staging directory. Restore
    /// returns the original to that directory, not its prior location.
    pub fn acknowledge_recycle(
        receipt: &CommitReceipt,
        staging_directory: &std::path::Path,
        explicitly_confirmed: bool,
    ) -> io::Result<Self> {
        if !explicitly_confirmed
            || !staging_directory.is_absolute()
            || staging_directory.components().any(|c| {
                matches!(
                    c,
                    std::path::Component::ParentDir | std::path::Component::CurDir
                )
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Explicit recycle staging destination approval required",
            ));
        }
        Ok(Self {
            source: receipt.source_identity().clone(),
            output: receipt.output_identity().clone(),
            source_path: receipt.source_path().to_owned(),
            output_path: receipt.destination.clone(),
            action: Action::Recycle,
            destination: Some(staging_directory.to_owned()),
        })
    }
    /// A move approval must name its exact destination explicitly.
    pub fn acknowledge_move(
        receipt: &CommitReceipt,
        destination: &std::path::Path,
        explicitly_confirmed: bool,
    ) -> io::Result<Self> {
        if !explicitly_confirmed
            || !destination.is_absolute()
            || destination == receipt.source_path()
            || destination == receipt.destination
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Explicit per-file move destination approval required",
            ));
        }
        Ok(Self {
            source: receipt.source_identity().clone(),
            output: receipt.output_identity().clone(),
            source_path: receipt.source_path().to_owned(),
            output_path: receipt.destination.clone(),
            action: Action::Move,
            destination: Some(destination.to_owned()),
        })
    }
}
/// Checked evidence retained for review. Possession does not itself mutate a file.
pub struct Eligibility {
    action: Action,
    source: SourceSnapshot,
    output: SourceSnapshot,
    _source_pin: ReadPin,
    _output_pin: ReadPin,
    reasons: Vec<String>,
    approved_destination: Option<PathBuf>,
}
// Only a move may rebind to a fresh ChangeTime. After capture all pins and
// revalidation checks use the complete live identity, including ChangeTime.
fn matches_source(action: Action, live: &SourceIdentity, committed: &SourceIdentity) -> bool {
    if cfg!(windows) && action == Action::Move {
        same_verified_output(live, committed)
    } else {
        live == committed
    }
}

fn identity_context(error: io::Error, label: &str) -> io::Error {
    if error.raw_os_error().is_some() { error } else {
        io::Error::new(error.kind(), format!("{label}: {error}"))
    }
}

impl Eligibility {
    pub(crate) fn source_identity(&self) -> &SourceIdentity {
        &self.source.identity
    }
    pub fn action(&self) -> Action {
        self.action
    }
    pub fn provenance(&self) -> Provenance {
        Provenance::VerifiedOutputPixelSemanticsUnspecified
    }
    pub fn protection_reasons(&self) -> &[String] {
        &self.reasons
    }
    pub(crate) fn approved_destination(&self) -> Option<&std::path::Path> {
        self.approved_destination.as_deref()
    }
    pub fn revalidate(&self, cancel: &AtomicBool) -> io::Result<()> {
        self.source.assert_unchanged(cancel).map_err(|e| identity_context(e, "Original verification"))?;
        let output = if self.action == Action::Move {
            self.output.assert_output_unchanged(cancel)
        } else {
            self.output.assert_unchanged(cancel)
        };
        output.map_err(|e| identity_context(e, "Output verification"))
    }
    /// Bind a candidate to the exact in-memory commit receipt, without
    /// providing authority to mutate either path.
    pub(crate) fn matches_receipt(&self, receipt: &CommitReceipt) -> bool {
        self.source.path() == receipt.source_path()
            && self.output.path() == receipt.destination
            && matches_source(self.action, self.source_identity(), receipt.source_identity())
            && same_verified_output(&self.output.identity, receipt.output_identity())
    }
}

/// An explicitly configured, deferred move for an independently verified original. This is not a general conversion proof.
#[cfg(windows)]
pub fn assess_automatic_verified(
    verified: &crate::original_protection_evidence::AutomaticReceipt,
    destination: &std::path::Path,
    enabled: bool,
    keep_if_not_smaller: bool,
    cancel: &AtomicBool,
) -> io::Result<Option<Eligibility>> {
    if !enabled {
        return Ok(None);
    }
    assess_protected_move(verified.commit(), destination, keep_if_not_smaller, cancel)
}

/// Only a non-overwriting move is available with general publication evidence.
/// Removal actions require the stronger automatic receipt.
#[cfg(windows)]
pub(crate) fn assess_protected_move(
    receipt: &CommitReceipt,
    destination: &std::path::Path,
    keep_if_not_smaller: bool,
    cancel: &AtomicBool,
) -> io::Result<Option<Eligibility>> {
    assess_pinned(receipt, destination, Action::Move, keep_if_not_smaller, cancel)
}

/// Pin files for removal retry checks without granting any action.
#[cfg(windows)]
pub(crate) fn assess_strict_retry(
    receipt: &CommitReceipt,
    destination: &std::path::Path,
    keep_if_not_smaller: bool,
    cancel: &AtomicBool,
) -> io::Result<Option<Eligibility>> {
    assess_pinned(receipt, destination, Action::Keep, keep_if_not_smaller, cancel)
}

#[cfg(windows)]
fn assess_pinned(
    receipt: &CommitReceipt,
    destination: &std::path::Path,
    action: Action,
    keep_if_not_smaller: bool,
    cancel: &AtomicBool,
) -> io::Result<Option<Eligibility>> {
    if !destination.is_absolute()
        || destination == receipt.source_path()
        || destination == receipt.destination
        || destination.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid automatic move destination",
        ));
    }
    let source = SourceSnapshot::capture(receipt.source_path(), cancel)?;
    if !matches_source(action, &source.identity, receipt.source_identity()) {
        return Err(io::Error::other("Source identity changed"));
    }
    let source_pin = source.pin_read_only(cancel).map_err(|e| identity_context(e, "Original pin"))?;
    let output = SourceSnapshot::capture(&receipt.destination, cancel)?;
    if !same_verified_output(&output.identity, receipt.output_identity()) {
        return Err(io::Error::other("Output identity changed"));
    }
    let output_pin = if action == Action::Move {
        output.pin_verified_output(cancel)
    } else {
        output.pin_read_only(cancel)
    }.map_err(|e| identity_context(e, "Output pin"))?;
    if keep_if_not_smaller && output.identity.size >= source.identity.size {
        return Ok(None);
    }
    // A same-volume handle rename preserves named streams and other links.
    // Destructive actions perform the stricter stream and link check separately.
    source.assert_unchanged(cancel).map_err(|e| identity_context(e, "Original verification"))?;
    if action == Action::Move {
        output.assert_output_unchanged(cancel)
    } else {
        output.assert_unchanged(cancel)
    }.map_err(|e| identity_context(e, "Output verification"))?;
    Ok(Some(Eligibility {
        action,
        source,
        output,
        _source_pin: source_pin,
        _output_pin: output_pin,
        reasons: vec![],
        approved_destination: Some(destination.to_owned()),
    }))
}

#[cfg(windows)]
pub fn assess_automatic_recycle(
    verified: &crate::original_protection_evidence::AutomaticReceipt,
    keep_if_not_smaller: bool,
    cancel: &AtomicBool,
) -> io::Result<Option<Eligibility>> {
    let parent = verified
        .commit()
        .source_path()
        .parent()
        .ok_or_else(|| io::Error::other("Source folder unavailable"))?;
    let mut eligibility =
        assess_strict_retry(verified.commit(), parent, keep_if_not_smaller, cancel)?;
    if let Some(value) = eligibility.as_mut() {
        verify_single_stream_and_link(value.source.path())?;
        value.action = Action::Recycle;
    }
    Ok(eligibility)
}

#[cfg(windows)]
pub fn assess_automatic_verified_delete(
    verified: &crate::original_protection_evidence::AutomaticReceipt,
    unused_move_destination: &std::path::Path,
    enabled: bool,
    keep_if_not_smaller: bool,
    cancel: &AtomicBool,
) -> io::Result<Option<Eligibility>> {
    if !enabled {
        return Ok(None);
    }
    let mut eligibility = assess_strict_retry(
        verified.commit(),
        unused_move_destination,
        keep_if_not_smaller,
        cancel,
    )?;
    if let Some(value) = eligibility.as_mut() {
        verify_single_stream_and_link(value.source.path())?;
        value.action = Action::Delete;
        value.approved_destination = None;
    }
    Ok(eligibility)
}

#[cfg(windows)]
pub(crate) fn verify_single_stream_and_link(path: &std::path::Path) -> io::Result<()> {
    use std::{
        fs::File,
        mem::{size_of, zeroed},
        os::windows::io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileStreamInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION,
    };
    let file = File::open(path)?;
    let handle = file.as_raw_handle() as _;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.nNumberOfLinks != 1 {
        return Err(io::Error::other(
            "Original has multiple links; review required",
        ));
    }
    let mut storage = vec![0u64; 8192];
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStreamInfo,
            storage.as_mut_ptr().cast(),
            (storage.len() * size_of::<u64>()) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let bytes = unsafe {
        std::slice::from_raw_parts(
            storage.as_ptr().cast::<u8>(),
            storage.len() * size_of::<u64>(),
        )
    };
    let next = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    let len = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if next != 0 || len % 2 != 0 || len > bytes.len() - 24 {
        return Err(io::Error::other(
            "Original has extra or invalid streams; review required",
        ));
    }
    let name: Vec<u16> = bytes[24..24 + len]
        .chunks_exact(2)
        .map(|v| u16::from_le_bytes([v[0], v[1]]))
        .collect();
    if String::from_utf16(&name).ok().as_deref() != Some("::$DATA") {
        return Err(io::Error::other(
            "Original has nonstandard streams; review required",
        ));
    }
    Ok(())
}
/// Only a successful in-memory verified commit receipt can be considered.
/// None, failed, interrupted, and review-only records never grant eligibility.
/// LossyJfifReceipt is deliberately not accepted by this initial boundary.
pub fn assess(
    receipt: Option<&CommitReceipt>,
    policy: Policy,
    approval: Option<ReviewApproval>,
    cancel: &AtomicBool,
) -> io::Result<Option<Eligibility>> {
    let Some(receipt) = receipt else {
        return Ok(None);
    };
    if policy.action == Action::Keep {
        return Ok(None);
    }
    if receipt.source_path() == receipt.destination
        || !receipt.source_path().is_absolute()
        || !receipt.destination.is_absolute()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Conflicting conversion paths",
        ));
    }
    let source = SourceSnapshot::capture(receipt.source_path(), cancel)?;
    if !matches_source(policy.action, &source.identity, receipt.source_identity()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Source changed since conversion",
        ));
    }
    let source_pin = source.pin_read_only(cancel)?;
    let output = SourceSnapshot::capture(&receipt.destination, cancel)?;
    if !same_verified_output(&output.identity, receipt.output_identity()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Output changed since conversion",
        ));
    }
    let output_pin = output.pin_read_only(cancel)?;
    source.assert_unchanged(cancel)?;
    output.assert_unchanged(cancel)?;
    if policy.keep_if_not_smaller && output.identity.size >= source.identity.size {
        return Ok(None);
    }
    let reasons = original_protection::protection_reasons(
        receipt.source_path(),
        None,
        &ProtectionSettings {
            output_bit_depth: OutputBitDepth::Unknown,
            keep_invisible: None,
            alpha_distance: None,
        },
    );
    if reasons.is_empty() {
        return Err(io::Error::other(
            "Identity-bound protection assessment unavailable",
        ));
    }
    let approval = approval.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Protected original requires explicit per-file review",
        )
    })?;
    if approval.action != policy.action
        || approval.source_path != receipt.source_path()
        || approval.output_path != receipt.destination
        || &approval.source != receipt.source_identity()
        || !same_verified_output(&approval.output, &output.identity)
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Approval does not match this conversion and action",
        ));
    }
    if matches!(policy.action, Action::Move | Action::Recycle) && approval.destination.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Move destination was not approved",
        ));
    }
    Ok(Some(Eligibility {
        action: policy.action,
        source,
        output,
        _source_pin: source_pin,
        _output_pin: output_pin,
        reasons,
        approved_destination: approval.destination,
    }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn automatic_move_rejects_hardlinks_and_alternate_streams() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("jxl-auto-streams-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let file = root.join("source.jpg");
        fs::write(&file, b"fixture").unwrap();
        verify_single_stream_and_link(&file).unwrap();
        let alias = root.join("alias.jpg");
        fs::hard_link(&file, &alias).unwrap();
        assert!(verify_single_stream_and_link(&file).is_err());
        fs::remove_file(&alias).unwrap();
        let alternate = root.join("source.jpg:extra");
        fs::write(&alternate, b"extra").unwrap();
        assert!(verify_single_stream_and_link(&file).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    use crate::{
        output_commit::commit_png, output_transaction::StagedOutput,
        pixel_conversion::ConvertedStage,
    };
    use std::fs;
    fn fixture() -> (PathBuf, CommitReceipt) {
        let root = std::env::temp_dir().join(format!("eligibility-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"original source content").unwrap();
        let cancel = AtomicBool::new(false);
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        stage.write_bounded(b"output", 1024, &cancel).unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = commit_png(
            ConvertedStage::fixture(stage, verified, source.clone(), snapshot),
            &source,
            &root.join("output.jxl"),
            &cancel,
        )
        .unwrap();
        (root, receipt)
    }
    #[test]
    fn requires_explicit_matching_review_and_never_mutates() {
        let (root, receipt) = fixture();
        let cancel = AtomicBool::new(false);
        let policy = Policy {
            action: Action::Move,
            keep_if_not_smaller: false,
        };
        assert!(assess(None, policy, None, &cancel).unwrap().is_none());
        assert!(assess(Some(&receipt), policy, None, &cancel).is_err());
        let destination = root.join("moved.png");
        assert!(ReviewApproval::acknowledge_move(&receipt, &destination, false).is_err());
        let wrong = ReviewApproval::acknowledge(&receipt, Action::Delete, true).unwrap();
        assert!(assess(Some(&receipt), policy, Some(wrong), &cancel).is_err());
        let (other_root, other_receipt) = fixture();
        let other_approval =
            ReviewApproval::acknowledge_move(&other_receipt, &other_root.join("moved.png"), true)
                .unwrap();
        assert!(assess(Some(&receipt), policy, Some(other_approval), &cancel).is_err());
        fs::remove_dir_all(other_root).unwrap();
        let approved = ReviewApproval::acknowledge_move(&receipt, &destination, true).unwrap();
        let candidate = assess(Some(&receipt), policy, Some(approved), &cancel)
            .unwrap()
            .unwrap();
        assert!(!candidate.protection_reasons().is_empty());
        assert!(candidate.matches_receipt(&receipt));
        assert_eq!(candidate.action(), Action::Move);
        assert_eq!(
            candidate.approved_destination(),
            Some(destination.as_path())
        );
        assert_eq!(
            candidate.provenance(),
            Provenance::VerifiedOutputPixelSemanticsUnspecified
        );
        candidate.revalidate(&cancel).unwrap();
        assert!(fs::write(receipt.source_path(), b"changed").is_err());
        assert!(fs::write(&receipt.destination, b"changed").is_err());
        drop(candidate);
        assert_eq!(
            fs::read(receipt.source_path()).unwrap(),
            b"original source content"
        );
        assert_eq!(fs::read(&receipt.destination).unwrap(), b"output");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn changed_sources_outputs_and_keep_policy_fail_closed() {
        let (root, receipt) = fixture();
        let cancel = AtomicBool::new(false);
        let policy = Policy {
            action: Action::Recycle,
            keep_if_not_smaller: false,
        };
        let approved =
            ReviewApproval::acknowledge_recycle(&receipt, &root.join("stage"), true).unwrap();
        fs::write(&receipt.destination, b"changed").unwrap();
        assert!(assess(Some(&receipt), policy, Some(approved), &cancel).is_err());
        assert_eq!(
            fs::read(receipt.source_path()).unwrap(),
            b"original source content"
        );
        fs::remove_dir_all(root).unwrap();
        let (root, receipt) = fixture();
        let approved =
            ReviewApproval::acknowledge_recycle(&receipt, &root.join("stage"), true).unwrap();
        fs::write(receipt.source_path(), b"source changed").unwrap();
        assert!(assess(Some(&receipt), policy, Some(approved), &cancel).is_err());
        assert_eq!(fs::read(&receipt.destination).unwrap(), b"output");
        assert!(assess(
            Some(&receipt),
            Policy {
                action: Action::Keep,
                keep_if_not_smaller: false
            },
            None,
            &cancel
        )
        .unwrap()
        .is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn keep_if_output_not_smaller_overrides_approval() {
        let root = std::env::temp_dir().join(format!("eligibility-size-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"tiny").unwrap();
        let cancel = AtomicBool::new(false);
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        stage
            .write_bounded(b"larger output", 1024, &cancel)
            .unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = commit_png(
            ConvertedStage::fixture(stage, verified, source.clone(), snapshot),
            &source,
            &root.join("out.jxl"),
            &cancel,
        )
        .unwrap();
        let approval = ReviewApproval::acknowledge(&receipt, Action::Delete, true).unwrap();
        assert!(assess(
            Some(&receipt),
            Policy {
                action: Action::Delete,
                keep_if_not_smaller: true
            },
            Some(approval),
            &cancel
        )
        .unwrap()
        .is_none());
        assert_eq!(fs::read(&source).unwrap(), b"tiny");
        fs::remove_dir_all(root).unwrap();
    }
}
