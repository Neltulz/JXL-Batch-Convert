use super::*;
use std::{collections::HashMap, fs};

#[test]
fn lossless_tga_is_independently_verified_and_preserves_source() {
    let root = std::env::temp_dir().join(format!("jxl-tga-lossless-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let source = root.join("source.tga");
    let mut bytes = vec![0u8; 18];
    bytes[2] = 2;
    bytes[12] = 2;
    bytes[14] = 1;
    bytes[16] = 24;
    bytes[17] = 0x20;
    bytes.extend_from_slice(&[3, 2, 1, 6, 5, 4]);
    fs::write(&source, &bytes).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let encoder = bin.join("cjxl.exe");
    let decoder = bin.join("djxl.exe");
    let inspector = bin.join("jxlinfo.exe");
    let cancel = AtomicBool::new(false);
    let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
    let tools = Tools {
        encoder: &encoder,
        decoder: &decoder,
        inspector: &inspector,
    };
    let mut wrong = identity.clone();
    wrong.sha256 = "0".repeat(64);
    assert!(crate::pixel_conversion::convert_tga(
        &source,
        &root,
        &root.join("journal"),
        &root,
        Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector
        },
        true,
        &cancel,
        std::time::Duration::from_secs(30),
        &wrong,
        Some(16 * 1024 * 1024),
        &crate::pixel_conversion::PngEncoding::default()
    )
    .is_err());
    let stage = crate::pixel_conversion::convert_tga(
        &source,
        &root,
        &root.join("journal"),
        &root,
        tools,
        true,
        &cancel,
        std::time::Duration::from_secs(30),
        &identity,
        Some(16 * 1024 * 1024),
        &crate::pixel_conversion::PngEncoding::default(),
    )
    .unwrap();
    let destination = root.join("lossless.jxl");
    crate::output_commit::commit_tga(stage, &source, &destination, &cancel, None).unwrap();
    assert!(destination.is_file());
    assert_eq!(fs::read(source).unwrap(), bytes);
    let scratch: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|v| v.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("jxl-archive-create-")
        })
        .collect();
    assert_eq!(scratch.len(), 1);
    assert_eq!(fs::read_dir(&scratch[0]).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn mixed_tga_continues_after_unsupported_image_and_preserves_originals() {
    use crate::{
        batch_scheduler::JobResult, checkpointed_batch::Completed, mixed_batch::MixedReceipt,
        per_file_settings::Choices,
    };
    let root = std::env::temp_dir().join(format!("jxl-mixed-tga-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let magick = bin.join("imagemagick/magick.exe");
    let good = root.join("good.tga");
    let alpha = root.join("bad.tga");
    let transparent = root.join("opaque.tga");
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
    let fixture = |typ: u8, depth: u8, descriptor: u8, data: &[u8]| {
        let mut bytes = vec![0; 18];
        bytes[2] = typ;
        bytes[12] = 2;
        bytes[14] = 1;
        bytes[16] = depth;
        bytes[17] = descriptor;
        bytes.extend_from_slice(data);
        bytes
    };
    fs::write(&good, fixture(2, 24, 0x20, &[0, 0, 255, 0, 128, 0])).unwrap();
    fs::write(&transparent, fixture(10, 24, 0x20, &[0x81, 3, 2, 1])).unwrap();
    fs::write(
        &alpha,
        fixture(2, 32, 0x28, &[0, 0, 255, 128, 0, 128, 0, 255]),
    )
    .unwrap();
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
        Some(JobResult::Success(Completed::Success(MixedReceipt::Tga(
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
    assert_eq!(fs::read(&alpha).unwrap(), original_alpha);
    let output = PathBuf::from(checkpoint.results[&ids[1]]["outputPath"].as_str().unwrap());
    let sixteen = PathBuf::from(checkpoint.results[&ids[3]]["outputPath"].as_str().unwrap());
    assert!(output.is_file());
    assert_ne!(output, occupied);
    assert_eq!(fs::read(occupied).unwrap(), b"existing output");
    assert!(sixteen.is_file());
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
