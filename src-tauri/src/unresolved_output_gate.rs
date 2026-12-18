//! Conservative pre-batch check. Journal/checkpoint records grant no authority.
//! Any unresolved publication blocks the batch, including a re-added alias.
use crate::output_commit::journal_io::LockedDirectory;
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

fn review() -> io::Error {
    io::Error::other("An output publication may be incomplete or its records cannot be verified. Automatic resolution is unavailable; inspect the retained conversion journals and checkpoints before retrying.")
}

pub(crate) fn publication_blocked(root: &Path, journal: &Path) -> io::Result<bool> {
    let _lease = crate::admission_lease::acquire_for_status(root)?;
    Ok(check(root, journal).is_err())
}

pub(crate) fn check(root: &Path, journal: &Path) -> io::Result<()> {
    let root_guard = LockedDirectory::open(root).map_err(|_| review())?;
    let journal_guard = LockedDirectory::open(journal).map_err(|_| review())?;
    let mut total = 0u64;
    let mut count = 0usize;
    for entry in fs::read_dir(root).map_err(|_| review())? {
        count += 1;
        if count > 100_000 {
            return Err(review());
        }
        let entry = entry.map_err(|_| review())?;
        let name = entry.file_name().into_string().map_err(|_| review())?;
        if name != "batch-queue.json"
            && !(name.starts_with("batch-queue.json.archived-") && name.ends_with(".json"))
        {
            continue;
        }
        let mut file = root_guard
            .read_locked(&entry.path())
            .map_err(|_| review())?;
        let len = file.metadata().map_err(|_| review())?.len();
        total = total
            .checked_add(len)
            .filter(|v| *v <= 128 * 1024 * 1024)
            .ok_or_else(review)?;
        if len > 64 * 1024 * 1024 {
            return Err(review());
        }
        let mut bytes = Vec::new();
        (&mut file)
            .take(len + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| review())?;
        let assessment = crate::queue_recovery::assess(&bytes, &std::collections::HashMap::new())
            .map_err(|_| review())?;
        if assessment
            .entries
            .iter()
            .any(|entry| entry.review_issue.as_deref() == Some("output-uncertain"))
        {
            return Err(review());
        }
    }
    count = 0;
    for entry in fs::read_dir(journal).map_err(|_| review())? {
        count += 1;
        if count > 100_000 {
            return Err(review());
        }
        let entry = entry.map_err(|_| review())?;
        let name = entry.file_name().into_string().map_err(|_| review())?;
        if let Some(id) = name.strip_suffix(".intent.json") {
            if uuid::Uuid::parse_str(id).is_err() {
                return Err(review());
            }
            let evidence =
                crate::output_commit::review_intent(&entry.path()).map_err(|_| review())?;
            if !evidence.completion_marker_present && !evidence.collision_marker_present {
                return Err(review());
            }
        } else if let Some(id) = name.strip_suffix(".committed.json") {
            if uuid::Uuid::parse_str(id).is_err() {
                return Err(review());
            }
            let intent = journal.join(format!("{id}.intent.json"));
            // Hold and validate the marker through the journal primitive; the
            // review function also verifies that its intent matches.
            let _marker = journal_guard
                .read_locked(&entry.path())
                .map_err(|_| review())?;
            let evidence = crate::output_commit::review_intent(&intent).map_err(|_| review())?;
            if !evidence.completion_marker_present {
                return Err(review());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_and_checkpoint_archival_are_mutually_exclusive() {
        use crate::admission_lease::{acquire, acquire_for_status};
        let root = std::env::temp_dir().join(format!("jxl-status-{}", uuid::Uuid::new_v4()));
        let journal = root.join("journal");
        fs::create_dir_all(&journal).unwrap();
        assert!(publication_blocked(&root, &journal).is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        let admission = acquire(&root).unwrap();
        let checkpoint = root.join("batch-queue.json");
        fs::write(&checkpoint, b"partial").unwrap();
        assert!(publication_blocked(&root, &journal).is_err());
        drop(admission);
        assert!(publication_blocked(&root, &journal).unwrap());

        let status = acquire_for_status(&root).unwrap();
        let guard = LockedDirectory::open(&root).unwrap();
        let reader = guard.read_locked(&checkpoint).unwrap();
        assert!(acquire(&root).is_err());
        drop(reader);
        drop(guard);
        drop(status);
        let admission = acquire(&root).unwrap();
        fs::rename(&checkpoint, root.join("batch-queue.json.archived-test.json")).unwrap();
        drop(admission);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unknown_intent_and_corrupt_checkpoint_block_even_after_restart() {
        let root = std::env::temp_dir().join(format!("jxl-output-gate-{}", uuid::Uuid::new_v4()));
        let journal = root.join("journal");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&journal).unwrap();
        assert!(check(&root, &journal).is_ok());
        let intent = journal.join(format!("{}.intent.json", uuid::Uuid::new_v4()));
        fs::write(&intent, b"partial").unwrap();
        assert!(check(&root, &journal).is_err());
        fs::remove_file(intent).unwrap();
        fs::write(
            root.join("batch-queue.json.archived-broken.json"),
            b"partial",
        )
        .unwrap();
        assert!(check(&root, &journal).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn archived_uncertain_output_blocks_but_normal_completed_checkpoint_does_not() {
        let root =
            std::env::temp_dir().join(format!("jxl-output-checkpoint-{}", uuid::Uuid::new_v4()));
        let journal = root.join("journal");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&journal).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let path = root.join("source.png");
        let mut checkpoint = serde_json::json!({"version":1,"settings":crate::settings::Settings::defaults("",4),"files":[{"id":id,"path":path,"name":"source.png","directory":root,"extension":".png","size":12}],"states":{&id:"succeeded"},"modified":{&id:0},"identities":{&id:{"device":"2","inode":"3","size":12,"modified":"42","changed":"43","sha256":"0".repeat(64)}}});
        let archive = root.join(format!(
            "batch-queue.json.archived-{}.json",
            uuid::Uuid::new_v4()
        ));
        fs::write(&archive, serde_json::to_vec(&checkpoint).unwrap()).unwrap();
        assert!(check(&root, &journal).is_ok());
        checkpoint["states"][&id] = "failed".into();
        checkpoint["results"] = serde_json::json!({&id:{"name":"source.png","status":"needs-review","reviewIssue":"output-uncertain","message":"Inspect output"}});
        fs::write(&archive, serde_json::to_vec(&checkpoint).unwrap()).unwrap();
        assert!(check(&root, &journal).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
