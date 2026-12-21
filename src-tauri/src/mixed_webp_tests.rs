use super::*;
use std::{collections::HashMap, fs, process::Command};

#[test]
fn mixed_webp_continues_after_unsupported_image_and_preserves_originals() {
    use crate::{
        batch_scheduler::JobResult, checkpointed_batch::Completed, mixed_batch::MixedReceipt,
        per_file_settings::Choices,
    };
    let root = std::env::temp_dir().join(format!("jxl-mixed-webp-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let magick = bin.join("imagemagick/magick.exe");
    let good = root.join("good.webp");
    let animated = root.join("animated.webp");
    let truncated = root.join("truncated.webp");
    let transparent = root.join("transparent.webp");
    let png = root.join("valid.png");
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
    assert!(Command::new(&magick)
        .args(["-size", "8x5", "xc:red", "-define", "webp:lossless=true"])
        .arg(&good)
        .status()
        .unwrap()
        .success());
    assert!(Command::new(&magick)
        .args([
            "-size",
            "8x5",
            "xc:red",
            "-alpha",
            "set",
            "-channel",
            "A",
            "-evaluate",
            "set",
            "50%",
            "+channel",
            "-define",
            "webp:lossless=true"
        ])
        .arg(&transparent)
        .status()
        .unwrap()
        .success());
    assert!(Command::new(&magick)
        .args(["-size", "8x5", "xc:red", "xc:blue", "-loop", "0"])
        .arg(&animated)
        .status()
        .unwrap()
        .success());
    let original_good = fs::read(&good).unwrap();
    let original_animation = fs::read(&animated).unwrap();
    // A complete animation is supported. A truncated VP8X header must still
    // fail independently, without blocking any of the supported files.
    fs::write(&truncated, &original_animation[..20]).unwrap();
    let ids = vec![
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
    ];
    let paths = HashMap::from([
        (ids[0].clone(), truncated.clone()),
        (ids[1].clone(), good.clone()),
        (ids[2].clone(), png.clone()),
        (ids[3].clone(), transparent.clone()),
        (ids[4].clone(), animated.clone()),
    ]);
    let (encoder, decoder, inspector) = (
        bin.join("cjxl.exe"),
        bin.join("djxl.exe"),
        bin.join("jxlinfo.exe"),
    );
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
        ("assumeUntaggedSrgb", json!(true)),
        ("distance", json!(1.5)),
        ("effort", json!(5)),
        ("mathMode", json!("modular")),
        ("forceVardct", json!(false)),
        ("encoderThreads", json!(1)),
    ] {
        v[key] = value;
    }
    let settings = Settings::parse(v).unwrap();
    let checkpoint_path = root.join("queue.json");
    let report = run_resolved_observed(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        &ids,
        &settings,
        &Choices::default(),
        checkpoint_path.clone(),
        &root.join("journal"),
        &root,
        &magick,
        &pt,
        &jt,
        &BatchControl::new(),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(matches!(
        &report.results.items[1],
        Some(JobResult::Success(Completed::Success(MixedReceipt::Webp(
            Some(_)
        ))))
    ));
    let checkpoint = QueueCheckpoint::new(checkpoint_path.clone())
        .read()
        .unwrap()
        .unwrap();
    assert_eq!(checkpoint.results[&ids[0]]["status"], "error");
    assert!(
        crate::queue_recovery::assess(&fs::read(&checkpoint_path).unwrap(), &HashMap::new())
            .is_ok()
    );
    assert_eq!(checkpoint.results[&ids[1]]["status"], "success");
    assert_eq!(checkpoint.results[&ids[2]]["status"], "success");
    assert_eq!(checkpoint.results[&ids[3]]["status"], "success");
    assert_eq!(checkpoint.results[&ids[3]]["encoding"], "lossy-pixels");
    assert_eq!(fs::read(&good).unwrap(), original_good);
    assert_eq!(checkpoint.results[&ids[4]]["status"], "success");
    assert_eq!(fs::read(&animated).unwrap(), original_animation);
    assert_eq!(fs::read(&truncated).unwrap(), original_animation[..20]);
    assert!(root.join("animated.jxl").is_file());
    assert!(root.join("good.jxl").is_file());
    assert_eq!(
        fs::metadata(&good).unwrap().modified().unwrap(),
        fs::metadata(root.join("good.jxl"))
            .unwrap()
            .modified()
            .unwrap()
    );
    assert!(!root.join("truncated.jxl").exists());
    super::assert_batch_scratch_removed(&root);
    fs::remove_dir_all(root).unwrap();
}
