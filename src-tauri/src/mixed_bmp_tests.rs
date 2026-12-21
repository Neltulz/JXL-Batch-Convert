use super::*;
use std::{collections::HashMap, fs};

#[test]
fn lossless_bmp_pixel_is_independently_verified_and_preserves_source() {
    let root =
        std::env::temp_dir().join(format!("jxl-bmp_pixel-lossless-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let source = root.join("source.bmp");
    let mut bytes = vec![0u8; 70];
    bytes[..2].copy_from_slice(b"BM");
    bytes[2..6].copy_from_slice(&70u32.to_le_bytes());
    bytes[10..14].copy_from_slice(&54u32.to_le_bytes());
    bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
    bytes[18..22].copy_from_slice(&2i32.to_le_bytes());
    bytes[22..26].copy_from_slice(&2i32.to_le_bytes());
    bytes[26..28].copy_from_slice(&1u16.to_le_bytes());
    bytes[28..30].copy_from_slice(&24u16.to_le_bytes());
    bytes[34..38].copy_from_slice(&16u32.to_le_bytes());
    bytes[54..62].copy_from_slice(&[255, 0, 0, 255, 255, 255, 0, 0]);
    bytes[62..70].copy_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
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
    assert!(crate::pixel_conversion::convert_bmp_pixel(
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
    let stage = crate::pixel_conversion::convert_bmp_pixel(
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
    crate::output_commit::commit_bmp_pixel(stage, &source, &destination, &cancel, None).unwrap();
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
fn mixed_bmp_continues_after_unsupported_image_and_preserves_originals() {
    use crate::{
        batch_scheduler::JobResult, checkpointed_batch::Completed, mixed_batch::MixedReceipt,
        per_file_settings::Choices,
    };
    let root = std::env::temp_dir().join(format!("jxl-mixed-bmp-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let magick = bin.join("imagemagick/magick.exe");
    let good = root.join("good.bmp");
    let alpha = root.join("bad.bmp");
    let transparent = root.join("opaque.bmp");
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
    let fixture = |top_down: bool, depth: u16| {
        let mut bytes = vec![0u8; 70];
        bytes[..2].copy_from_slice(b"BM");
        bytes[2..6].copy_from_slice(&70u32.to_le_bytes());
        bytes[10..14].copy_from_slice(&54u32.to_le_bytes());
        bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
        bytes[18..22].copy_from_slice(&2i32.to_le_bytes());
        bytes[22..26].copy_from_slice(&(if top_down { -2i32 } else { 2i32 }).to_le_bytes());
        bytes[26..28].copy_from_slice(&1u16.to_le_bytes());
        bytes[28..30].copy_from_slice(&depth.to_le_bytes());
        bytes[34..38].copy_from_slice(&16u32.to_le_bytes());
        bytes[54..62].copy_from_slice(&[255, 0, 0, 255, 255, 255, 0, 0]);
        bytes[62..70].copy_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
        bytes
    };
    fs::write(&good, fixture(false, 24)).unwrap();
    fs::write(&transparent, fixture(true, 24)).unwrap();
    fs::write(&alpha, fixture(false, 32)).unwrap();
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
    let mut v = serde_json::to_value(Settings::defaults("", 16)).unwrap();
    v["compareNearLossless"] = json!(false);
    v["originalAction"] = json!("keep");
    v["protectedOriginalAction"] = json!("keep");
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
        Some(JobResult::Success(Completed::Success(
            MixedReceipt::BmpPixel(Some(_))
        )))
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
    assert!(output
        .file_name()
        .unwrap()
        .to_string_lossy()
        .contains("out-8bit"));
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
