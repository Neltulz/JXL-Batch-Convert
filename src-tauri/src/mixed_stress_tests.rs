//! Headless performance regression; run explicitly with --ignored --nocapture.
use super::*;
use std::{collections::HashMap, fs, time::Instant};
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0, 0, 0, 12, 73,
    68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0, 0, 73,
    69, 78, 68, 174, 66, 96, 130,
];
#[test]
#[ignore = "Explicit performance test: runs 2,500 real conversions"]
fn mixed_large_batch_headless_stress() {
    use crate::batch_scheduler::{BatchEvent, JobResult};
    use crate::checkpointed_batch::CheckpointNotice;
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let (encoder, decoder, inspector, magick) = (
        bin.join("cjxl.exe"),
        bin.join("djxl.exe"),
        bin.join("jxlinfo.exe"),
        bin.join("imagemagick/magick.exe"),
    );
    assert!(
        [&encoder, &decoder, &inspector, &magick]
            .iter()
            .all(|p| p.is_file()),
        "Bundled tools unavailable"
    );
    let root = std::env::temp_dir().join(format!("jxl-stress-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let mut ids = Vec::new();
    let mut paths = HashMap::new();
    for n in 0..2500 {
        let path = root.join(format!("input-{n}.png"));
        fs::write(&path, PNG).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        paths.insert(id.clone(), path);
        ids.push(id);
    }
    let mut v = serde_json::to_value(Settings::defaults("", 8)).unwrap();
    for (k, value) in [
        ("originalAction", json!("keep")),
        ("protectedOriginalAction", json!("keep")),
        ("keepOriginalIfNotSmaller", json!(false)),
        ("outputMode", json!("original")),
        ("existingAction", json!("skip")),
        ("appendNames", json!(false)),
        ("copyOutputCreationTime", json!(false)),
        ("copyOutputModifiedTime", json!(false)),
        ("distance", json!(0)),
        ("effort", json!(3)),
        ("mathMode", json!("modular")),
        ("forceVardct", json!(false)),
        ("encoderThreads", json!(1)),
        ("maxJobs", json!(8)),
        ("encoderTimeoutMinutes", json!(1)),
    ] {
        v[k] = value;
    }
    let settings = Settings::parse(v).unwrap();
    let checkpoint = root.join("checkpoint.json");
    let pt = Tools {
        encoder: &encoder,
        decoder: &decoder,
        inspector: &inspector,
    };
    let jt = JpegTools {
        encoder: &encoder,
        decoder: &decoder,
    };
    let mut finished = vec![false; ids.len()];
    let mut result_count = 0usize;
    let mut progress_count = 0usize;
    let start = Instant::now();
    let report = run_resolved_observed(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "unauthorized"))
        },
        &ids,
        &settings,
        &crate::per_file_settings::Choices::default(),
        checkpoint.clone(),
        &root.join("journal"),
        &root,
        &magick,
        &pt,
        &jt,
        &BatchControl::new(),
        &AtomicBool::new(false),
        |notice| match notice {
            CheckpointNotice::Result { index, result } => {
                assert!(!finished[index]);
                finished[index] = true;
                result_count += 1;
                assert!(matches!(result, JobResult::Success(_)));
                if result_count % 250 == 0 {
                    let current = QueueCheckpoint::new(checkpoint.clone())
                        .read()
                        .unwrap()
                        .unwrap();
                    let active = current
                        .states
                        .values()
                        .filter(|s| **s == QueueState::Active)
                        .count();
                    assert!(active <= 8);
                    eprintln!(
                        "completed {result_count}/2500 in {:.1}s, active={active}",
                        start.elapsed().as_secs_f64()
                    );
                }
            }
            CheckpointNotice::Progress(BatchEvent::JobFinished { index, .. }) => {
                assert!(finished[index]);
                progress_count += 1;
            }
            _ => {}
        },
    )
    .unwrap();
    assert!(!report.results.cancelled);
    assert_eq!(result_count, 2500);
    assert_eq!(progress_count, 2500);
    let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
    assert!(saved.states.values().all(|s| *s == QueueState::Succeeded));
    assert_eq!(fs::read(&paths[&ids[0]]).unwrap(), PNG);
    assert_eq!(fs::read(&paths[&ids[2499]]).unwrap(), PNG);
    eprintln!("2500 completed in {:.1}s", start.elapsed().as_secs_f64());
    fs::remove_dir_all(root).unwrap();
}
