use super::*;
use std::{collections::HashMap, fs};

#[test]
fn mixed_batch_converts_reviewed_sdr_and_keeps_unsupported_or_unreviewed_jxr() {
    use crate::{
        batch_scheduler::JobResult,
        checkpointed_batch::Completed,
        mixed_batch::MixedReceipt,
        per_file_settings::{Choices, Color},
    };
    let root = std::env::temp_dir().join(format!("jxl-mixed-jxr-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let png = root.join("good.png");
    fs::write(
        &png,
        [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 2, 0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0,
            0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146,
            239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ],
    )
    .unwrap();
    let files = [
        (
            "sdr.jxr",
            include_bytes!("../../tests/fixtures/jxr/sdr8.jxr").as_slice(),
        ),
        (
            "hdr.jxr",
            include_bytes!("../../tests/fixtures/jxr/hdr32.jxr").as_slice(),
        ),
        (
            "icc.jxr",
            include_bytes!("../../tests/fixtures/jxr/profile8.jxr").as_slice(),
        ),
        (
            "unreviewed.jxr",
            include_bytes!("../../tests/fixtures/jxr/sdr8.jxr").as_slice(),
        ),
        (
            "lossy.jxr",
            include_bytes!("../../tests/fixtures/jxr/sdr8.jxr").as_slice(),
        ),
    ];
    for (name, data) in files {
        fs::write(root.join(name), data).unwrap();
    }
    let mut paths = HashMap::new();
    let png_id = uuid::Uuid::new_v4().to_string();
    paths.insert(png_id.clone(), png.clone());
    let mut ids = vec![png_id];
    let mut choices = Choices::default();
    let cancel = AtomicBool::new(false);
    for (name, _) in files {
        let id = uuid::Uuid::new_v4().to_string();
        let path = root.join(name);
        if name != "unreviewed.jxr" && name != "icc.jxr" {
            choices.colors.insert(id.clone(), Some(Color::Srgb));
            choices.identities.insert(
                id.clone(),
                Some(SourceSnapshot::capture(&path, &cancel).unwrap().identity),
            );
        }
        if name == "lossy.jxr" {
            choices.encoding.insert(
                id.clone(),
                Some(crate::per_file_settings::EncodingOverride {
                    distance: Some(1.5),
                    effort: Some(5),
                    output_bit_depth: None,
                }),
            );
        }
        paths.insert(id.clone(), path);
        ids.push(id);
    }
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let (encoder, decoder, inspector, magick) = (
        root.join("custom-cjxl.exe"),
        bin.join("djxl.exe"),
        bin.join("jxlinfo.exe"),
        bin.join("imagemagick/magick.exe"),
    );
    fs::copy(bin.join("cjxl.exe"), &encoder).unwrap();
    let grants = crate::encoder_grants::EncoderGrants::default();
    let grant = grants.authorize_selected(&encoder).unwrap();
    let pt = Tools {
        encoder: &encoder,
        decoder: &decoder,
        inspector: &inspector,
    };
    let jt = JpegTools {
        encoder: &encoder,
        decoder: &decoder,
    };
    let mut v = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    v["compareNearLossless"] = json!(false);
    for (key, value) in [
        ("originalAction", json!("keep")),
        ("protectedOriginalAction", json!("keep")),
        ("keepOriginalIfNotSmaller", json!(false)),
        ("outputMode", json!("original")),
        ("existingAction", json!("skip")),
        ("appendNames", json!(false)),
        ("copyOutputCreationTime", json!(true)),
        ("copyOutputModifiedTime", json!(true)),
        ("distance", json!(0)),
        ("effort", json!(4)),
        ("mathMode", json!("modular")),
        ("forceVardct", json!(false)),
        ("encoderThreads", json!(1)),
    ] {
        v[key] = value;
    }
    let checkpoint_path = root.join("queue.json");
    let settings = Settings::parse(v).unwrap();
    let report = run_resolved_observed(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        &ids,
        &settings,
        &choices,
        checkpoint_path.clone(),
        &root.join("journal"),
        &root,
        &magick,
        &pt,
        &jt,
        &BatchControl::new(),
        &cancel,
        |_| {},
    )
    .unwrap();
    assert!(matches!(
        &report.results.items[0],
        Some(JobResult::Success(Completed::Success(MixedReceipt::Png(
            Some(_)
        ))))
    ));
    assert!(matches!(
        &report.results.items[1],
        Some(JobResult::Success(Completed::Success(MixedReceipt::Jxr(
            Some(_)
        ))))
    ));
    let checkpoint = QueueCheckpoint::new(checkpoint_path)
        .read()
        .unwrap()
        .unwrap();
    for id in [&ids[2], &ids[4]] {
        assert_eq!(checkpoint.results[id]["status"], "needs-review");
    }
    assert_eq!(checkpoint.results[&ids[3]]["status"], "success");
    assert_eq!(checkpoint.results[&ids[3]]["sourceColor"], "embedded ICC");
    assert_eq!(
        checkpoint.results[&ids[5]]["status"], "success",
        "lossy JXR result: {}; resource error: {:?}",
        checkpoint.results[&ids[5]], report.resource_error
    );
    assert_eq!(checkpoint.results[&ids[5]]["encoding"], "lossy-pixels");
    assert_eq!(checkpoint.results[&ids[5]]["distance"], 1.5);
    assert_eq!(checkpoint.results[&ids[5]]["effort"], 5);
    for (name, data) in files {
        assert_eq!(fs::read(root.join(name)).unwrap(), data);
    }
    assert!(root.join("sdr.jxl").exists());
    assert!(!root.join("hdr.jxl").exists() && !root.join("unreviewed.jxl").exists());
    assert!(root.join("icc.jxl").exists());
    let output_before = fs::read(root.join("sdr.jxl")).unwrap();
    let mut changed = files[0].1.to_vec();
    changed.extend_from_slice(b"changed after review");
    fs::write(root.join("sdr.jxr"), &changed).unwrap();
    let stale_checkpoint = root.join("stale-queue.json");
    run_resolved_observed(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        &ids,
        &settings,
        &choices,
        stale_checkpoint.clone(),
        &root.join("journal"),
        &root,
        &magick,
        &pt,
        &jt,
        &BatchControl::new(),
        &cancel,
        |_| {},
    )
    .unwrap();
    let stale = QueueCheckpoint::new(stale_checkpoint)
        .read()
        .unwrap()
        .unwrap();
    assert_eq!(stale.results[&ids[1]]["status"], "needs-review");
    assert_eq!(stale.results[&ids[1]]["reviewIssue"], "source-changed");
    assert_eq!(fs::read(root.join("sdr.jxl")).unwrap(), output_before);
    grant.check().unwrap();
    drop(grant);
    drop(grants);
    fs::remove_dir_all(root).unwrap();
}
