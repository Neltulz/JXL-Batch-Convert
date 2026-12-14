use super::*;
use std::{collections::HashMap, fs, time::Duration};
#[test]
fn mixed_lossy_avif_uses_per_file_settings_and_keeps_originals() {
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let (magick, avifenc, avifdec, cjxl, djxl, jxlinfo) = (
        bin.join("imagemagick/magick.exe"),
        bin.join("avifenc.exe"),
        bin.join("avifdec.exe"),
        bin.join("cjxl.exe"),
        bin.join("djxl.exe"),
        bin.join("jxlinfo.exe"),
    );
    if [&magick, &avifenc, &avifdec, &cjxl, &djxl, &jxlinfo]
        .iter()
        .any(|p| !p.is_file())
    {
        return;
    }
    let root = std::env::temp_dir().join(format!("jxl-avif-mixed-lossy-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let png = root.join("source.png");
    let avif = root.join("source.avif");
    let other = root.join("other.png");
    let cancel = AtomicBool::new(false);
    {
        let mut e = png::Encoder::new(fs::File::create(&png).unwrap(), 16, 16);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let data: Vec<u8> = (0..256)
            .flat_map(|n| {
                [
                    (n % 256) as u8,
                    ((n * 3) % 256) as u8,
                    ((n * 7) % 256) as u8,
                ]
            })
            .collect();
        e.write_header().unwrap().write_image_data(&data).unwrap();
    }
    fs::copy(&png, &other).unwrap();
    crate::process_runner::run_tool(
        &avifenc,
        &[
            "--depth".into(),
            "10".into(),
            "--cicp".into(),
            "1/13/1".into(),
            png.as_os_str().into(),
            avif.as_os_str().into(),
        ],
        &cancel,
        Duration::from_secs(30),
    )
    .unwrap();
    let original = fs::read(&avif).unwrap();
    let ids: Vec<_> = (0..2).map(|_| uuid::Uuid::new_v4().to_string()).collect();
    let paths: HashMap<_, _> = [
        (ids[0].clone(), other.clone()),
        (ids[1].clone(), avif.clone()),
    ]
    .into();
    let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    for (key, v) in [
        ("originalAction", json!("keep")),
        ("protectedOriginalAction", json!("keep")),
        ("keepOriginalIfNotSmaller", json!(false)),
        ("outputMode", json!("original")),
        ("existingAction", json!("skip")),
        ("appendNames", json!(false)),
        ("copyOutputCreationTime", json!(false)),
        ("copyOutputModifiedTime", json!(false)),
        ("distance", json!(1.5)),
        ("effort", json!(5)),
        ("mathMode", json!("vardct")),
        ("forceVardct", json!(true)),
        ("encoderThreads", json!(1)),
        ("encoderTimeoutMinutes", json!(1)),
    ] {
        value[key] = v;
    }
    let settings = Settings::parse(value).unwrap();
    let mut choices = crate::per_file_settings::Choices::default();
    choices.encoding.insert(
        ids[1].clone(),
        Some(crate::per_file_settings::EncodingOverride {
            distance: Some(2.0),
            effort: Some(3),
            output_bit_depth: None,
        }),
    );
    choices.identities.insert(
        ids[1].clone(),
        Some(SourceSnapshot::capture(&avif, &cancel).unwrap().identity),
    );
    let pt = Tools {
        encoder: &cjxl,
        decoder: &djxl,
        inspector: &jxlinfo,
    };
    let jt = JpegTools {
        encoder: &cjxl,
        decoder: &djxl,
    };
    let checkpoint = root.join("checkpoint.json");
    let report = run_resolved_observed(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("not authorized"))
        },
        &ids,
        &settings,
        &choices,
        checkpoint.clone(),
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
    assert!(!report.results.cancelled);
    let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
    assert_eq!(
        saved.states[&ids[0]],
        QueueState::Succeeded,
        "{:?}",
        saved.results
    );
    assert_eq!(
        saved.states[&ids[1]],
        QueueState::Succeeded,
        "{:?}",
        saved.results
    );
    assert_eq!(saved.results[&ids[1]]["encoding"], "lossy-avif");
    assert_eq!(saved.results[&ids[1]]["distance"], 2.0);
    assert_eq!(saved.results[&ids[1]]["effort"], 3);
    assert_eq!(fs::read(&avif).unwrap(), original);
    let Some(crate::batch_scheduler::JobResult::Success(
        crate::checkpointed_batch::Completed::Success(crate::mixed_batch::MixedReceipt::Avif(
            Some(receipt),
        )),
    )) = &report.results.items[1]
    else {
        panic!("missing AVIF receipt")
    };
    let review = crate::output_commit::review_intent(&receipt.intent_path).unwrap();
    assert_eq!(
        review.intent.encoding_evidence,
        Some(crate::output_commit::EncodingEvidence::LossyPixels)
    );
    assert!(review.completion_marker_present);
    fs::remove_dir_all(root).unwrap();
}
