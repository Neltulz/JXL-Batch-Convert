use super::*;
use std::{collections::HashMap, fs};

pub(super) fn fixture(indices: &[u8]) -> Vec<u8> {
    let mut data = b"GIF89a".to_vec();
    data.extend_from_slice(&[2, 0, 1, 0, 0x80, 0, 0]);
    data.extend_from_slice(&[255, 0, 0, 0, 0, 255]);
    data.extend_from_slice(&[0x2c, 0, 0, 0, 0, 2, 0, 1, 0, 0, 2]);
    let encoded = weezl::encode::Encoder::new(weezl::BitOrder::Lsb, 2)
        .encode(indices)
        .unwrap();
    data.push(encoded.len() as u8);
    data.extend(encoded);
    data.extend([0, 0x3b]);
    data
}

#[test]
#[ignore = "requires explicitly selected GIF source"]
fn selected_animated_gif_runs_in_mixed_batch() {
    use crate::{batch_scheduler::JobResult, checkpointed_batch::Completed, mixed_batch::MixedReceipt, per_file_settings::Choices};
    let actual = PathBuf::from(std::env::var_os("JXL_TEST_ANIMATED_GIF").unwrap());
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("input.gif");
    fs::copy(&actual, &source).unwrap();
    let before = fs::read(&source).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let ids = vec![id.clone()];
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
    let (encoder, decoder, inspector, magick) = (bin.join("cjxl.exe"), bin.join("djxl.exe"), bin.join("jxlinfo.exe"), bin.join("imagemagick/magick.exe"));
    let mut raw = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    raw["originalAction"] = json!("keep");
    raw["protectedOriginalAction"] = json!("keep");
    let settings = Settings::parse(raw).unwrap();
    let checkpoint_path = root.path().join("queue.json");
    let report = run_resolved_observed(
        |key| if key == id { Ok(source.clone()) } else { Err(io::Error::other("unknown")) },
        &ids, &settings, &Choices::default(), checkpoint_path.clone(), &root.path().join("journal"), root.path(), &magick,
        &Tools { encoder: &encoder, decoder: &decoder, inspector: &inspector },
        &JpegTools { encoder: &encoder, decoder: &decoder },
        &BatchControl::new(), &AtomicBool::new(false), |_| {},
    ).unwrap();
    assert!(matches!(&report.results.items[0], Some(JobResult::Success(Completed::Success(MixedReceipt::Gif(Some(_)))))));
    let checkpoint = QueueCheckpoint::new(checkpoint_path).read().unwrap().unwrap();
    assert_eq!(checkpoint.results[&id]["status"], "success");
    assert_eq!(checkpoint.results[&id]["message"], "Animated GIF converted; original retained.");
    assert_eq!(fs::read(&source).unwrap(), before);
}

#[test]
fn lossless_gif_is_independently_verified_and_preserves_source() {
    let root = std::env::temp_dir().join(format!("jxl-gif-lossless-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let source = root.join("source.gif");
    let bytes = fixture(&[0, 1]);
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
    assert!(crate::pixel_conversion::convert_gif(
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
    let stage = crate::pixel_conversion::convert_gif(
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
    crate::output_commit::commit_gif(stage, &source, &destination, &cancel, None).unwrap();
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
fn mixed_gif_continues_after_unsupported_image_and_preserves_originals() {
    use crate::{
        batch_scheduler::JobResult, checkpointed_batch::Completed, mixed_batch::MixedReceipt,
        per_file_settings::Choices,
    };
    let root = std::env::temp_dir().join(format!("jxl-mixed-gif-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let magick = bin.join("imagemagick/magick.exe");
    let good = root.join("good.gif");
    let alpha = root.join("bad.gif");
    let transparent = root.join("opaque.gif");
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
    let mut animated = fixture(&[0, 1]);
    animated.pop();
    animated.extend_from_slice(&fixture(&[0, 1])[19..]);
    fs::write(&good, fixture(&[0, 1])).unwrap();
    fs::write(&transparent, fixture(&[1, 0])).unwrap();
    fs::write(&alpha, animated).unwrap();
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
        Some(JobResult::Success(Completed::Success(MixedReceipt::Gif(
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
    assert!(output
        .file_name()
        .unwrap()
        .to_string_lossy()
        .contains("8b"));
    assert_ne!(output, occupied);
    assert_eq!(fs::read(occupied).unwrap(), b"existing output");
    assert!(sixteen.is_file());
    assert!(sixteen
        .file_name()
        .unwrap()
        .to_string_lossy()
        .contains("sRGB-asm"));
    assert_eq!(
        fs::metadata(&good).unwrap().modified().unwrap(),
        fs::metadata(output).unwrap().modified().unwrap()
    );
    assert!(!root.join("bad.jxl").exists());
    fs::remove_dir_all(root).unwrap();
}
