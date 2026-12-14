//! Fail-closed boundary for the future Windows original move transaction.
//!
//! No path-based copy/delete or rename implementation is safe to expose here:
//! the current journal is review-only, and path checks in the catalog do not
//! hold ancestor directory handles against junction swaps. A move requires an
//! identity-checked source and independently verified output, durable intent,
//! a no-clobber same-volume rename (or separately verified copy for a different
//! volume), and recoverable journal state before source removal. It must also
//! coordinate thumbnail readers and handle an interrupted journal update.
//!
//! `VerifiedMoveRequest` currently carries paths and a journal ID, but neither
//! a held source handle nor an independently verified output identity. The
//! existing review journal cannot authorize an action and lacks a locked,
//! durable intent-to-completion transaction. Before this boundary can move a
//! file, it also needs held non-reparse parent directories, source and output
//! handles which prevent replacement/mutation, same-volume identity checks,
//! no-clobber handle-based rename, post-rename identity verification, and
//! recovery for failures after rename. Recycle staging additionally requires
//! identity-bound staging and an independently confirmed Recycle Bin result.
//! A failed or interrupted journal update must retain the original (or the
//! staged file) for explicit review; a journal record alone is not authority.

use std::{io, path::Path};

/// This request describes intent only; none of its fields is authority to move.
pub struct VerifiedMoveRequest<'a> {
    pub source: &'a Path,
    pub destination: &'a Path,
    pub verified_output: &'a Path,
    pub journal_id: &'a str,
}

/// Refuses all moves until handle-based validation and durable recovery are
/// integrated. In particular it does not open, create, copy, rename or delete
/// any path, including when a destination already exists.
pub fn move_verified(_request: &VerifiedMoveRequest<'_>) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Original move is unavailable until handle-verified, journaled transactions are implemented; original retained",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn refusal_does_not_touch_source_output_or_existing_destination() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("jxl-move-refusal-{}-{now}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        let output = root.join("output.jxl");
        let destination = root.join("destination.png");
        fs::write(&source, b"original").unwrap();
        fs::write(&output, b"output").unwrap();
        fs::write(&destination, b"existing").unwrap();
        let error = move_verified(&VerifiedMoveRequest {
            source: &source,
            destination: &destination,
            verified_output: &output,
            journal_id: "not-authority",
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read(&output).unwrap(), b"output");
        assert_eq!(fs::read(&destination).unwrap(), b"existing");
        fs::remove_file(&source).unwrap();
        fs::remove_file(&output).unwrap();
        fs::remove_file(&destination).unwrap();
        fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn nonexistent_or_relative_paths_do_not_trigger_filesystem_access() {
        let error = move_verified(&VerifiedMoveRequest {
            source: Path::new("missing/source"),
            destination: Path::new("missing/destination"),
            verified_output: Path::new("missing/output"),
            journal_id: "",
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }
}
