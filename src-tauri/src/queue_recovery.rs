//! Read-only assessment of an Electron-format checkpoint.
//!
//! This is deliberately not a recovery command and does not open source files,
//! alter a checkpoint, start a batch, or authorize any original-file action.
//! The caller must independently obtain source identities for these exact paths
//! and obtain explicit user approval before offering any action.

use crate::{
    checkpoint::{Checkpoint, QueueState},
    settings::Settings,
    source_identity::SourceIdentity,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Component, Path},
};

const MAX_CHECKPOINT_BYTES: usize = 64 * 1024 * 1024;

/// Identity observations must be captured from the named source by a trusted
/// backend caller, using held-handle validation; renderer input is not evidence.
pub struct Observation {
    pub path: String,
    pub identity: SourceIdentity,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Disposition {
    PendingNeedsApproval,
    InterruptedNeedsApproval,
    SourceNeedsReview,
    SourceChangedNeedsReview,
    IdentityUnverified,
    CompletedForReview,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub path: String,
    pub state: QueueState,
    pub disposition: Disposition,
    pub review_issue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewed_choices: Option<crate::per_file_settings::StoredChoices>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Assessment {
    pub entries: Vec<Entry>,
    /// Even an explicitly reviewed interrupted batch must retain originals and
    /// avoid overwriting outputs when a caller later constructs a new request.
    pub conservative_settings: Settings,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn valid_absolute_path(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute()
        && !path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
}

/// Only a complete recorded fingerprint can establish an exact source match.
/// Legacy records lacking a content hash remain unverified.
fn matches_recorded_identity(saved: &Value, observed: &SourceIdentity) -> bool {
    let Some(saved) = saved.as_object() else {
        return false;
    };
    if saved.len() != 6 {
        return false;
    }
    let Ok(identity) = serde_json::from_value::<SourceIdentity>(Value::Object(saved.clone()))
    else {
        return false;
    };
    identity.device.parse::<u64>().is_ok()
        && identity.inode.parse::<u64>().is_ok_and(|n| n != 0)
        && identity.modified.parse::<i128>().is_ok()
        && identity.changed.parse::<i128>().is_ok()
        && identity.sha256.len() == 64
        && identity.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        && identity == *observed
}

fn review_issue(checkpoint: &Checkpoint, id: &str) -> io::Result<Option<String>> {
    let Some(value) = checkpoint.results.get(id) else {
        return Ok(None);
    };
    if value.get("status").and_then(Value::as_str) != Some("needs-review") {
        return Ok(None);
    }
    if checkpoint.states.get(id) != Some(&QueueState::Failed) {
        return Err(invalid("Inconsistent review result state"));
    }
    let issue = value
        .get("reviewIssue")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("Missing review issue"))?;
    if !matches!(
        issue,
        "exr-missing-color"
            | "exr-channels"
            | "iff-unknown-color"
            | "floating-point-bit-depth"
            | "exr-lossless-effort"
            | "source-changed"
            | "output-uncertain"
    ) {
        return Err(invalid("Unsupported review issue"));
    }
    Ok(Some(issue.to_owned()))
}

/// Parse and classify a bounded checkpoint. Current settings must pass the
/// Tauri schema after the supported Electron migrations. No entry is
/// automatically resumed.
pub fn assess(bytes: &[u8], observations: &HashMap<String, Observation>) -> io::Result<Assessment> {
    if bytes.len() > MAX_CHECKPOINT_BYTES {
        return Err(invalid("Checkpoint is too large"));
    }
    let checkpoint: Checkpoint =
        serde_json::from_slice(bytes).map_err(|_| invalid("Invalid checkpoint JSON or schema"))?;
    checkpoint.validate()?;
    let migrated =
        crate::settings_migration::migrate_electron_settings(checkpoint.settings.clone())
            .map_err(|_| invalid("Unsupported or invalid checkpoint settings"))?;
    let mut settings = serde_json::to_value(migrated).map_err(|_| invalid("Invalid settings"))?;
    let values = settings
        .as_object_mut()
        .ok_or_else(|| invalid("Invalid settings"))?;
    values.insert("existingAction".into(), "rename-new".into());
    values.insert("originalAction".into(), "keep".into());
    values.insert("protectOriginals".into(), true.into());
    values.insert("protectedOriginalAction".into(), "keep".into());
    let conservative_settings =
        Settings::parse(settings).map_err(|_| invalid("Invalid safe settings"))?;
    let mut paths = HashSet::new();
    let mut entries = Vec::with_capacity(checkpoint.files.len());
    for file in &checkpoint.files {
        let id = file
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("Missing file ID"))?;
        let path = file
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("Missing file path"))?;
        if !valid_absolute_path(path) || !paths.insert(path.to_lowercase()) {
            return Err(invalid("Unsafe or duplicated source path"));
        }
        // Validate required Electron InputFile shape. Additional file metadata is
        // opaque here and must be validated separately before being restored.
        for key in ["name", "directory", "extension"] {
            if !file.get(key).is_some_and(Value::is_string) {
                return Err(invalid("Invalid file metadata"));
            }
        }
        if !file
            .get("size")
            .and_then(Value::as_f64)
            .is_some_and(|n| n.is_finite() && n >= 0.0)
        {
            return Err(invalid("Invalid source size"));
        }
        let state = *checkpoint
            .states
            .get(id)
            .ok_or_else(|| invalid("Missing file state"))?;
        let issue = review_issue(&checkpoint, id)?;
        let same = observations.get(id).is_some_and(|observation| {
            observation.path == path
                && checkpoint.identities.get(id).is_some_and(|identity| {
                    matches_recorded_identity(identity, &observation.identity)
                })
        });
        let stored = file
            .get("reviewedChoices")
            .map(|value| {
                let extension = file
                    .get("extension")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("Missing source extension"))?;
                crate::per_file_settings::StoredChoices::parse(value, id, extension)
                    .map_err(invalid)
            })
            .transpose()?;
        let choices_match = stored.as_ref().is_none_or(|choices| {
            choices.reviewed_identity.as_ref().is_none_or(|identity| {
                observations.get(id).is_some_and(|observation| {
                    observation.path == path && observation.identity == *identity
                })
            })
        });
        let disposition = if issue.as_deref() == Some("output-uncertain") {
            Disposition::CompletedForReview
        } else if !choices_match && matches!(state, QueueState::Pending | QueueState::Active) {
            Disposition::SourceChangedNeedsReview
        } else {
            match (state, issue.is_some(), same) {
                (QueueState::Pending, _, true) => Disposition::PendingNeedsApproval,
                (QueueState::Active, _, true) => Disposition::InterruptedNeedsApproval,
                (QueueState::Pending | QueueState::Active, _, false) => {
                    Disposition::IdentityUnverified
                }
                (QueueState::Failed, true, true) => Disposition::SourceNeedsReview,
                (QueueState::Failed, true, false) => Disposition::SourceChangedNeedsReview,
                _ => Disposition::CompletedForReview,
            }
        };
        entries.push(Entry {
            id: id.into(),
            path: path.into(),
            state,
            disposition,
            review_issue: issue,
            reviewed_choices: if choices_match && same { stored } else { None },
        });
    }
    Ok(Assessment {
        entries,
        conservative_settings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const ID: &str = "00000000-0000-4000-8000-000000000001";
    #[test]
    fn uncertain_output_is_not_offered_as_a_source_review_or_retry() {
        let mut checkpoint = fixture("failed");
        checkpoint["results"] = json!({ID:{"name":"source.png","status":"needs-review","reviewIssue":"output-uncertain","message":"Inspect output"}});
        let assessment = assess(&serde_json::to_vec(&checkpoint).unwrap(), &observation()).unwrap();
        assert_eq!(
            assessment.entries[0].disposition,
            Disposition::CompletedForReview
        );
    }
    #[test]
    fn versioned_choices_are_validated_and_recovered_only_for_exact_source() {
        let mut checkpoint = fixture("pending");
        let identity = &observation()[ID].identity;
        checkpoint["files"][0]["reviewedChoices"] =
            json!({"version":1,"encoding":{"distance":0.5,"effort":5},"reviewedIdentity":identity});
        let bytes = serde_json::to_vec(&checkpoint).unwrap();
        let exact = assess(&bytes, &observation()).unwrap();
        assert_eq!(
            exact.entries[0].disposition,
            Disposition::PendingNeedsApproval
        );
        assert_eq!(
            exact.entries[0]
                .reviewed_choices
                .as_ref()
                .unwrap()
                .encoding
                .as_ref()
                .unwrap()
                .effort,
            Some(5)
        );
        let mut changed = observation();
        changed.get_mut(ID).unwrap().identity.sha256 = "1".repeat(64);
        let rejected = assess(&bytes, &changed).unwrap();
        assert_eq!(
            rejected.entries[0].disposition,
            Disposition::SourceChangedNeedsReview
        );
        assert!(rejected.entries[0].reviewed_choices.is_none());
        let missing = assess(&bytes, &HashMap::new()).unwrap();
        assert!(missing.entries[0].reviewed_choices.is_none());
        checkpoint["files"][0]["reviewedChoices"]["version"] = json!(2);
        assert!(assess(&serde_json::to_vec(&checkpoint).unwrap(), &observation()).is_err());
        checkpoint["files"][0]["reviewedChoices"]["version"] = json!(1);
        checkpoint["files"][0]["reviewedChoices"]["encoding"]["effort"] = json!(99);
        assert!(assess(&serde_json::to_vec(&checkpoint).unwrap(), &observation()).is_err());
        checkpoint["files"][0]["reviewedChoices"]["encoding"]["effort"] = json!(5);
        checkpoint["files"][0]["reviewedChoices"]["reviewedIdentity"]["unexpected"] = json!(true);
        assert!(assess(&serde_json::to_vec(&checkpoint).unwrap(), &observation()).is_err());
        let old = assess(
            &serde_json::to_vec(&fixture("pending")).unwrap(),
            &observation(),
        )
        .unwrap();
        assert!(old.entries[0].reviewed_choices.is_none());
    }
    #[test]
    fn migrates_older_settings_but_keeps_recovery_conservative() {
        let mut checkpoint = fixture("pending");
        let settings = checkpoint["settings"].as_object_mut().unwrap();
        settings.remove("folderDefaultsVersion");
        settings.remove("protectOriginals");
        let assessment = assess(&serde_json::to_vec(&checkpoint).unwrap(), &observation()).unwrap();
        let settings = serde_json::to_value(assessment.conservative_settings).unwrap();
        assert_eq!(settings["originalAction"], "keep");
        assert_eq!(settings["existingAction"], "rename-new");
    }
    fn fixture(state: &str) -> Value {
        let path = std::env::temp_dir().join("recovery-source.png");
        let settings = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        json!({"version":1,"settings":settings,"files":[{"id":ID,"path":path,"name":"recovery-source.png","directory":std::env::temp_dir(),"extension":".png","size":12}],"states":{ID:state},"modified":{ID:0},"identities":{ID:observation()[ID].identity}})
    }
    fn observation() -> HashMap<String, Observation> {
        [(
            ID.into(),
            Observation {
                path: std::env::temp_dir()
                    .join("recovery-source.png")
                    .to_string_lossy()
                    .into_owned(),
                identity: SourceIdentity {
                    device: "2".into(),
                    inode: "3".into(),
                    size: 12,
                    modified: "42".into(),
                    changed: "43".into(),
                    sha256: "0".repeat(64),
                },
            },
        )]
        .into()
    }
    fn run(v: &Value, observations: &HashMap<String, Observation>) -> io::Result<Assessment> {
        assess(&serde_json::to_vec(v).unwrap(), observations)
    }
    #[test]
    fn pending_and_interrupted_require_approval_and_safe_settings() {
        for (state, expected) in [
            ("pending", Disposition::PendingNeedsApproval),
            ("active", Disposition::InterruptedNeedsApproval),
        ] {
            let assessment = run(&fixture(state), &observation()).unwrap();
            assert_eq!(assessment.entries[0].disposition, expected);
            let settings = serde_json::to_value(assessment.conservative_settings).unwrap();
            assert_eq!(settings["originalAction"], "keep");
            assert_eq!(settings["protectedOriginalAction"], "keep");
            assert_eq!(settings["existingAction"], "rename-new");
        }
    }
    #[test]
    fn missing_and_changed_identity_never_become_eligible() {
        let checkpoint = fixture("pending");
        assert_eq!(
            run(&checkpoint, &HashMap::new()).unwrap().entries[0].disposition,
            Disposition::IdentityUnverified
        );
        let mut observed = observation();
        observed.get_mut(ID).unwrap().identity.changed = "44".into();
        assert_eq!(
            run(&checkpoint, &observed).unwrap().entries[0].disposition,
            Disposition::IdentityUnverified
        );
    }
    #[test]
    fn tauri_identity_requires_exact_hash_and_all_fields() {
        let mut checkpoint = fixture("pending");
        let current = observation();
        checkpoint["identities"][ID] = serde_json::to_value(&current[ID].identity).unwrap();
        assert_eq!(
            run(&checkpoint, &current).unwrap().entries[0].disposition,
            Disposition::PendingNeedsApproval
        );
        let mut changed = observation();
        changed.get_mut(ID).unwrap().identity.sha256 = "1".repeat(64);
        assert_eq!(
            run(&checkpoint, &changed).unwrap().entries[0].disposition,
            Disposition::IdentityUnverified
        );
        checkpoint["identities"][ID]["unexpected"] = json!(true);
        assert_eq!(
            run(&checkpoint, &current).unwrap().entries[0].disposition,
            Disposition::IdentityUnverified
        );
        checkpoint["identities"][ID]
            .as_object_mut()
            .unwrap()
            .remove("unexpected");
        checkpoint["identities"][ID]["sha256"] = json!("not-a-hash");
        assert_eq!(
            run(&checkpoint, &current).unwrap().entries[0].disposition,
            Disposition::IdentityUnverified
        );
    }
    #[test]
    fn legacy_metadata_without_hash_is_unverified_even_when_it_matches() {
        let mut checkpoint = fixture("pending");
        checkpoint["identities"][ID] =
            json!({"device":"2","inode":"3","size":"12","modified":"42","changed":"43"});
        assert_eq!(
            run(&checkpoint, &observation()).unwrap().entries[0].disposition,
            Disposition::IdentityUnverified
        );
    }
    #[test]
    fn failed_review_with_changed_source_requires_new_review() {
        let mut checkpoint = fixture("failed");
        checkpoint["results"] = json!({ID:{"name":"recovery-source.png","status":"needs-review","reviewIssue":"iff-unknown-color"}});
        assert_eq!(
            run(&checkpoint, &observation()).unwrap().entries[0].disposition,
            Disposition::SourceNeedsReview
        );
        let entry = run(&checkpoint, &HashMap::new()).unwrap().entries.remove(0);
        assert_eq!(entry.disposition, Disposition::SourceChangedNeedsReview);
    }
    #[test]
    fn invalid_tampered_and_relative_records_fail_closed() {
        assert!(assess(b"{broken", &HashMap::new()).is_err());
        let mut checkpoint = fixture("pending");
        checkpoint["states"][ID] = "invented".into();
        assert!(run(&checkpoint, &observation()).is_err());
        let mut checkpoint = fixture("pending");
        checkpoint["files"][0]["path"] = "../source.png".into();
        assert!(run(&checkpoint, &observation()).is_err());
        let mut checkpoint = fixture("pending");
        checkpoint["settings"]["originalAction"] = "invalid".into();
        assert!(run(&checkpoint, &observation()).is_err());
    }
    #[test]
    fn extra_or_invalid_saved_identity_is_unverified() {
        let mut checkpoint = fixture("active");
        checkpoint["identities"][ID]["inode"] = "0".into();
        assert_eq!(
            run(&checkpoint, &observation()).unwrap().entries[0].disposition,
            Disposition::IdentityUnverified
        );
        let mut checkpoint = fixture("active");
        checkpoint["identities"][ID]["unexpected"] = true.into();
        assert_eq!(
            run(&checkpoint, &observation()).unwrap().entries[0].disposition,
            Disposition::IdentityUnverified
        );
    }

    #[test]
    fn inconsistent_review_and_duplicate_paths_are_rejected() {
        let mut checkpoint = fixture("failed");
        checkpoint["results"] = json!({ID:{"name":"source.png","status":"needs-review","reviewIssue":"not-a-real-issue"}});
        assert!(run(&checkpoint, &observation()).is_err());
        checkpoint["results"][ID]["reviewIssue"] = "iff-unknown-color".into();
        checkpoint["states"][ID] = "pending".into();
        assert!(run(&checkpoint, &observation()).is_err());
        let mut checkpoint = fixture("pending");
        let second_id = "00000000-0000-4000-8000-000000000002";
        let mut duplicate = checkpoint["files"][0].clone();
        duplicate["id"] = second_id.into();
        checkpoint["files"].as_array_mut().unwrap().push(duplicate);
        checkpoint["states"][second_id] = "pending".into();
        assert!(run(&checkpoint, &observation()).is_err());
    }

    #[test]
    fn supplied_observation_must_belong_to_exact_recorded_path() {
        let checkpoint = fixture("pending");
        let mut observed = observation();
        observed.get_mut(ID).unwrap().path.push_str(".other");
        assert_eq!(
            run(&checkpoint, &observed).unwrap().entries[0].disposition,
            Disposition::IdentityUnverified
        );
    }
}
