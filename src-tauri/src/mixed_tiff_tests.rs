use super::*;
use std::{collections::HashMap, fs};

#[test]
fn mixed_tiff_continues_after_unsupported_image_and_preserves_originals() {
    use crate::{
        batch_scheduler::JobResult, checkpointed_batch::Completed, mixed_batch::MixedReceipt,
        per_file_settings::Choices,
    };
    let root = std::env::temp_dir().join(format!("jxl-mixed-tiff-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let magick = bin.join("imagemagick/magick.exe");
    let good = root.join("good.tiff");
    let alpha = root.join("bad.tiff");
    let transparent = root.join("sixteen.tiff");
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
    use tiff::{
        encoder::{colortype, TiffEncoder},
        tags::Tag,
    };
    let mut writer = TiffEncoder::new(fs::File::create(&good).unwrap()).unwrap();
    let mut image = writer.new_image::<colortype::RGB8>(2, 1).unwrap();
    let icc = fs::read(bin.join("imagemagick/sRGB.icc")).unwrap();
    image
        .encoder()
        .write_tag(Tag::IccProfile, icc.as_slice())
        .unwrap();
    image
        .encoder()
        .write_tag(Tag::Software, "TIFF fixture")
        .unwrap();
    image.write_data(&[255, 0, 0, 0, 128, 0]).unwrap();
    drop(writer);
    let mut writer = TiffEncoder::new(fs::File::create(&transparent).unwrap()).unwrap();
    writer
        .write_image::<colortype::RGB16>(2, 1, &[65535, 0, 0, 0, 32768, 0])
        .unwrap();
    drop(writer);
    fs::write(&alpha, b"invalid tiff").unwrap();
    let original_good = fs::read(&good).unwrap();
    let original_alpha = fs::read(&alpha).unwrap();
    let ids = vec![
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
    ];
    let paths = HashMap::from([
        (ids[0].clone(), alpha.clone()),
        (ids[1].clone(), good.clone()),
        (ids[2].clone(), png.clone()),
        (ids[3].clone(), transparent.clone()),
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
        ("outputMode", json!("subfolder")),
        ("subfolder", json!("converted")),
        ("existingAction", json!("rename-new")),
        ("appendNames", json!(true)),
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
    let occupied = crate::mixed_output_plan::base_with_review(
        &good,
        &settings,
        None,
        None,
        None,
        Path::new(""),
    )
    .unwrap();
    fs::create_dir_all(occupied.parent().unwrap()).unwrap();
    fs::write(&occupied, b"existing output").unwrap();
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
        Some(JobResult::Success(Completed::Success(MixedReceipt::Tiff(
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
    assert_eq!(checkpoint.results[&ids[1]]["sourceColor"], "Embedded ICC");
    assert_eq!(
        checkpoint.results[&ids[1]]["message"],
        "TIFF descriptive metadata remains in the retained original"
    );
    assert_eq!(checkpoint.results[&ids[2]]["status"], "success");
    assert_eq!(checkpoint.results[&ids[3]]["status"], "success");
    assert_eq!(checkpoint.results[&ids[3]]["encoding"], "lossy-pixels");
    assert_eq!(fs::read(&good).unwrap(), original_good);
    assert_eq!(fs::read(&alpha).unwrap(), original_alpha);
    let output = PathBuf::from(checkpoint.results[&ids[1]]["outputPath"].as_str().unwrap());
    let sixteen = PathBuf::from(checkpoint.results[&ids[3]]["outputPath"].as_str().unwrap());
    assert!(output.is_file());
    assert_ne!(output, occupied);
    let name = output.file_name().unwrap().to_string_lossy();
    assert!(name.contains("[ICC]"));
    assert!(!name.contains("sRGB-assumed"));
    assert_eq!(fs::read(occupied).unwrap(), b"existing output");
    assert!(sixteen.is_file());
    assert!(sixteen
        .file_name()
        .unwrap()
        .to_string_lossy()
        .contains("16"));
    assert!(sixteen
        .file_name()
        .unwrap()
        .to_string_lossy()
        .contains("sRGB-assumed"));
    assert_eq!(
        fs::metadata(&good).unwrap().modified().unwrap(),
        fs::metadata(output).unwrap().modified().unwrap()
    );
    assert!(!root.join("bad.jxl").exists());
    fs::remove_dir_all(root).unwrap();
}
