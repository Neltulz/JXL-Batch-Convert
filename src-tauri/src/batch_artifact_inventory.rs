//! Bounded read-only inventory of application-owned batch artifacts.
//! Filenames and contents are untrusted; nothing here authorizes or resumes work.
use crate::output_commit::journal_io::LockedDirectory;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, io, path::Path};

const MAX_ENTRIES: usize = 100_000;

pub fn inventory(root: &Path, journal: bool) -> io::Result<Vec<Value>> {
    let _guard = LockedDirectory::open(root)?;
    let mut result = Vec::new();
    for entry in fs::read_dir(root)? {
        if result.len() >= MAX_ENTRIES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Batch artifact inventory exceeds limit",
            ));
        }
        let entry = entry?;
        let path = entry.path();
        let display = path.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Invalid batch artifact path")
        })?;
        if display.encode_utf16().count() > 32767 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Batch artifact path exceeds limit",
            ));
        }
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Invalid batch artifact name")
        })?;
        // The retry inventory validates and presents its own records.
        if journal && name == "original-retries" && LockedDirectory::open(&path).is_ok() {
            continue;
        }
        let kind = if !journal {
            "Retained scratch artifact"
        } else if name.ends_with(".json") {
            "Unverified journal record"
        } else {
            "Unknown journal entry"
        };
        let id = format!("batch-artifact-{:x}", Sha256::digest(display.as_bytes()));
        result.push(json!({"id":id,"path":display,"state":"failed","disposition":"artifactNeedsReview","reviewIssue":null,"artifactKind":kind}));
    }
    result.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(result)
}
