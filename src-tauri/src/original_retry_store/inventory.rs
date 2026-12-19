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
    crate::history_visibility::original_key(("interrupted-original-v1", phase, proof.0))
}

fn interrupted(
    dir: &LockedDirectory,
    path: &Path,
    key: &str,
    phase: &str,
) -> io::Result<RetryReview> {
    let r = read_evidence(dir, path, key, phase)?.0;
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
    Ok(RetryReview {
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
    })
}

fn saved_rows(
    journal: &Path,
    decoder: &Path,
    registry: &crate::original_review_receipts::ReceiptRegistry,
) -> io::Result<Vec<RetryReview>> {
    let mut reviews = Vec::new();
    let path = directory(journal);
    if path.try_exists()? {
        let guard = LockedDirectory::open(&path)?;
        let root = journal.parent().ok_or_else(invalid)?;
        let profile = LockedDirectory::open(root)?;
        let outcomes = Outcomes::open(journal);
        let mut keys = std::collections::BTreeSet::new();
        for (n, item) in fs::read_dir(&path)?.enumerate() {
            if n >= 100_000 {
                return Err(invalid());
            }
            let name = item?.file_name();
            let Some((key, "retry" | "plan" | "claimed")) =
                name.to_str().and_then(|n| n.rsplit_once('.'))
            else {
                continue;
            };
            if canonical(key) {
                keys.insert(key.to_owned());
            }
        }
        for key in &keys {
            let exists = |phase: &str| path.join(format!("{key}.{phase}")).try_exists();
            if exists("complete")? {
                continue;
            }
            if reviews.len() >= 10000 {
                return Err(invalid());
            }
            if exists("claimed")? || !exists("retry")? {
                let phase = if exists("claimed")? {
                    "claimed"
                } else {
                    "plan"
                };
                if read_evidence(&guard, &path, key, phase)
                    .is_ok_and(|proof| outcomes.completes(key, &proof))
                {
                    continue;
                }
                if interruption_key(journal, key)
                    .is_ok_and(|k| crate::history_visibility::hidden(&profile, root, &k))
                {
                    continue;
                }
                reviews.push(
                    interrupted(&guard, &path, key, phase)
                        .unwrap_or_else(|_| RetryReview::unavailable(key)),
                );
                continue;
            }
            let saved = match load(journal, key, decoder) {
                Ok(v) => v,
                Err(_) => {
                    reviews.push(RetryReview::unavailable(key));
                    continue;
                }
            };
            let mut review = saved.review();
            if registry.get_retry(saved.file_id()).is_ok_and(|e| {
                e.receipt.commit().intent_path == saved.entry.receipt.commit().intent_path
            }) {
                review.retry_storage = Some("saved");
            }
            saved
                .entry
                .check_review(&mut review, &AtomicBool::new(false));
            reviews.push(review);
        }
    }
    Ok(reviews)
}

pub(crate) fn list(
    journal: &Path,
    decoder: &Path,
    registry: &crate::original_review_receipts::ReceiptRegistry,
) -> io::Result<Vec<RetryReview>> {
    let mut reviews = saved_rows(journal, decoder, registry).unwrap_or_else(|_| {
        let mut row = RetryReview::unavailable("retry-inventory");
        row.message =
            "Saved original actions could not be read. Check the recovery folder and refresh."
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
