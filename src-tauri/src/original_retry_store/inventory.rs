//! Review-only inventory. No action or helper is started when listing saved failures.
use super::*;
pub(crate) fn interruption_key(journal: &Path, key: &str) -> io::Result<String> {
    let path = directory(journal);
    let dir = LockedDirectory::open(&path)?;
    if !canonical(key) || path.join(format!("{key}.complete")).try_exists()? {
        return Err(invalid());
    }
    let phase = if path.join(format!("{key}.claimed")).try_exists()? {
        "claimed"
    } else {
        if path.join(format!("{key}.retry")).try_exists()? {
            return Err(invalid());
        }
        "plan"
    };
    let proof = read_evidence(&dir, &path, key, phase)?;
    interruption_id(phase, &proof)
}

fn interruption_id(phase: &str, proof: &Authenticated) -> io::Result<String> {
    crate::history_visibility::original_key(("interrupted-original-v1", phase, &proof.0))
}

fn interrupted(key: &str, proof: Authenticated) -> RetryReview {
    let r = proof.0;
    let (action, destination, advice) = match r.action {
        Action::Move { destination, .. } => (
            "move",
            Some(destination),
            "Check both the source and move destination.",
        ),
        Action::Delete => (
            "delete",
            None,
            "Check whether the original still exists before doing anything else.",
        ),
        Action::Recycle => (
            "recycle",
            None,
            "Check the Recycle Bin and the staging location in recycle history.",
        ),
    };
    let message = format!("The original {action} was interrupted and may already have completed. {advice} Retry is disabled. Dismiss after review.");
    RetryReview {
        id: key.into(),
        publication_id: Some(key.into()),
        file_id: r.file_id,
        source_path: r.source,
        output_path: r.output,
        destination_path: destination,
        staging_path: None,
        status: "blocked",
        reasons: vec![],
        message,
        retry_storage: Some("interrupted"),
        keep_if_not_smaller: r.keep_if_not_smaller,
        retry_action: None,
    }
}

// Keep scanning past historical files and blocked rows. Only retained reviews
// count toward the memory limit, and actionable retries displace blocked rows.
const MAX_REVIEWS: usize = 10_000;

fn collect_rows(
    names: impl Iterator<Item = io::Result<std::ffi::OsString>>,
    mut inspect: impl FnMut(&str, &str) -> io::Result<Option<RetryReview>>,
) -> Vec<RetryReview> {
    let mut ready = Vec::new();
    let mut blocked = Vec::new();
    let mut incomplete = false;
    for name in names {
        let Ok(name) = name else {
            incomplete = true;
            continue;
        };
        let Some((key, phase @ ("retry" | "plan" | "claimed"))) =
            name.to_str().and_then(|n| n.rsplit_once('.'))
        else {
            continue;
        };
        if !canonical(key) {
            continue;
        }
        let row = match inspect(key, phase) {
            Ok(None) => continue,
            Ok(Some(row)) => row,
            Err(_) => RetryReview::unavailable(key),
        };
        if ready.len() + blocked.len() == MAX_REVIEWS {
            incomplete = true;
            if row.retry_action.is_none() {
                continue;
            }
            if blocked.pop().is_none() {
                break;
            }
        }
        if row.retry_action.is_some() {
            ready.push(row);
        } else {
            blocked.push(row);
        }
    }
    ready.extend(blocked);
    if incomplete {
        let mut warning = RetryReview::unavailable("retry-inventory");
        warning.message = "Some saved original actions could not be listed. Refresh the log and check the original and output folders.".into();
        ready.push(warning);
    }
    ready
}

fn saved_rows(
    journal: &Path,
    decoder: &Path,
    registry: &crate::original_review_receipts::ReceiptRegistry,
) -> io::Result<Vec<RetryReview>> {
    let path = directory(journal);
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let guard = LockedDirectory::open(&path)?;
    let root = journal.parent().ok_or_else(invalid)?;
    let profile = LockedDirectory::open(root)?;
    let mut outcomes = None;
    let names = fs::read_dir(&path)?.map(|item| item.map(|entry| entry.file_name()));
    Ok(collect_rows(names, |key, phase| {
        // A plan can remain alongside a retry or claim. Inspect only the
        // highest-priority phase without retaining every historical key.
        let exists = |suffix: &str| path.join(format!("{key}.{suffix}")).try_exists();
        if exists("complete")?
            || (phase != "claimed" && exists("claimed")?)
            || (phase == "plan" && exists("retry")?)
        {
            return Ok(None);
        }
        if phase != "retry" {
            let proof = read_evidence(&guard, &path, key, phase)?;
            if outcomes
                .get_or_insert_with(|| Outcomes::open(journal))
                .completes(key, &proof)
                || interruption_id(phase, &proof)
                    .is_ok_and(|k| crate::history_visibility::hidden(&profile, root, &k))
            {
                return Ok(None);
            }
            return Ok(Some(interrupted(key, proof)));
        }
        let saved = load(journal, key, decoder)?;
        let mut review = saved.review();
        if registry.get_retry(saved.file_id()).is_ok_and(|e| {
            e.receipt.commit().intent_path == saved.entry.receipt.commit().intent_path
        }) {
            review.retry_storage = Some("saved");
        }
        saved
            .entry
            .check_review(&mut review, &AtomicBool::new(false));
        Ok(Some(review))
    }))
}
pub(crate) fn list(
    journal: &Path,
    decoder: &Path,
    registry: &crate::original_review_receipts::ReceiptRegistry,
) -> io::Result<Vec<RetryReview>> {
    let mut reviews = saved_rows(journal, decoder, registry).unwrap_or_else(|_| {
        let mut row = RetryReview::unavailable("retry-inventory");
        row.message =
            "Saved original actions could not be read. Refresh the log and check the original and output folders."
                .into();
        vec![row]
    });
    for mut review in registry.retry_entries()? {
        let Ok(entry) = registry.get_retry(&review.file_id) else {
            continue;
        };
        if !entry.durable
            && !entry
                .receipt
                .commit()
                .mutation_possible
                .load(Ordering::Acquire)
        {
            // The initial plan may still be present after a failed persistence attempt.
            if let Ok(key) = id(entry.receipt.commit()) {
                reviews.retain(|row| row.id != key);
            }
            entry.check_review(&mut review, &AtomicBool::new(false));
            reviews.push(review);
        }
    }
    reviews.sort_by(|a, b| a.source_path.cmp(&b.source_path).then(a.id.cmp(&b.id)));
    Ok(reviews)
}

#[test]
fn large_history_and_read_errors_do_not_crowd_out_late_retries() {
    use uuid::Uuid;
    let pending = Uuid::new_v4().to_string();
    let history = (0..100_001).map(|n| Ok(format!("{}.complete", Uuid::from_u128(n)).into()));
    let unreadable =
        (0..MAX_REVIEWS).map(|n| Ok(format!("{}.retry", Uuid::from_u128(n as u128)).into()));
    let names = history
        .chain(unreadable)
        .chain([Err(invalid()), Ok(format!("{pending}.retry").into())]);
    let rows = collect_rows(names, |key, phase| {
        assert_eq!(phase, "retry");
        if key != pending {
            return Err(invalid());
        }
        let mut row = RetryReview::unavailable(key);
        row.retry_action = Some("move");
        Ok(Some(row))
    });
    assert_eq!(rows.len(), MAX_REVIEWS + 1);
    assert_eq!(rows.iter().filter(|r| r.retry_action.is_some()).count(), 1);
    assert!(rows
        .iter()
        .any(|r| r.id == pending && r.retry_action == Some("move")));
    assert!(rows
        .iter()
        .any(|r| r.id == "retry-inventory" && r.retry_action.is_none()));
}
