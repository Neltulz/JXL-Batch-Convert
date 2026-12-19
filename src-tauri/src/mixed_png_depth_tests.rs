use super::*;
use std::{collections::HashMap, fs, sync::atomic::AtomicBool};
#[test]
fn mixed_png_depths_and_text_convert_while_unsupported_metadata_fails_individually() {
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
    if [&encoder, &decoder, &inspector, &magick]
        .iter()
        .any(|p| !p.is_file())
    {
        return;
    }
    let root = std::env::temp_dir().join(format!("mixed-png-depths-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let mut paths = HashMap::new();
    let mut originals = HashMap::new();
    let mut ids = Vec::new();
    for (name, color, depth) in [
        ("rgb8", png::ColorType::Rgb, png::BitDepth::Eight),
        ("rgba16", png::ColorType::Rgba, png::BitDepth::Sixteen),
        ("gray8", png::ColorType::Grayscale, png::BitDepth::Eight),
        (
            "grayalpha16",
            png::ColorType::GrayscaleAlpha,
            png::BitDepth::Sixteen,
        ),
        ("indexed", png::ColorType::Indexed, png::BitDepth::Eight),
        ("metadata", png::ColorType::Grayscale, png::BitDepth::Eight),
        ("srgb-gamma", png::ColorType::Rgb, png::BitDepth::Eight),
        ("unknown-chunk", png::ColorType::Rgb, png::BitDepth::Eight),
    ] {
        let path = root.join(format!("{name}.png"));
        let channels = match color {
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            png::ColorType::GrayscaleAlpha => 2,
            _ => 1,
        };
        let pixels = vec![
            if color == png::ColorType::Indexed {
                0u8
            } else {
                127u8
            };
            13 * 7
                * channels
                * if depth == png::BitDepth::Sixteen {
                    2
                } else {
                    1
                }
        ];
        {
            let mut f = fs::File::create(&path).unwrap();
            let mut enc = png::Encoder::new(&mut f, 13, 7);
            enc.set_color(color);
            enc.set_depth(depth);
            if color == png::ColorType::Indexed {
                enc.set_palette(vec![255, 0, 0]);
            }
            enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            if name == "metadata" {
                enc.add_text_chunk("Comment".into(), "review".into())
                    .unwrap();
            }
            let mut writer = enc.write_header().unwrap();
            if name == "srgb-gamma" {
                writer.write_chunk(png::chunk::ChunkType(*b"gAMA"), &45455u32.to_be_bytes()).unwrap();
                writer.write_chunk(png::chunk::ChunkType(*b"pHYs"), &[0, 0, 0x0e, 0xc4, 0, 0, 0x0e, 0xc4, 1]).unwrap();
            }
            if name == "unknown-chunk" {
                writer
                    .write_chunk(png::chunk::ChunkType(*b"vpAg"), b"private metadata")
                    .unwrap();
            }
            writer.write_image_data(&pixels).unwrap();
        }
        let id = uuid::Uuid::new_v4().to_string();
        originals.insert(id.clone(), fs::read(&path).unwrap());
        paths.insert(id.clone(), path);
        ids.push(id);
    }
    let mut v = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    for (key, value) in [
        ("originalAction", json!("keep")),
        ("protectedOriginalAction", json!("keep")),
        ("keepOriginalIfNotSmaller", json!(false)),
        ("outputMode", json!("original")),
        ("existingAction", json!("rename-new")),
        ("appendNames", json!(true)),
        ("filenameBitDepth", json!(true)),
        ("copyOutputCreationTime", json!(false)),
        ("copyOutputModifiedTime", json!(false)),
        ("distance", json!(1.0)),
        ("effort", json!(4)),
        ("mathMode", json!("vardct")),
        ("forceVardct", json!(true)),
        ("encoderThreads", json!(1)),
        ("encoderTimeoutMinutes", json!(1)),
    ] {
        v[key] = value;
    }
    let settings = Settings::parse(v).unwrap();
    let pt = Tools {
        encoder: &encoder,
        decoder: &decoder,
        inspector: &inspector,
    };
    let jt = JpegTools {
        encoder: &encoder,
        decoder: &decoder,
    };
    let cancel = AtomicBool::new(false);
    let checkpoint = root.join("checkpoint.json");
    let report = run_resolved(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        &ids,
        &settings,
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
    let (unsupported_id, supported_ids) = ids.split_last().unwrap();
    let unsupported_index = supported_ids.len();
    let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
    for (index, id) in supported_ids.iter().enumerate() {
        assert!(
            matches!(
                report.results.items[index],
                Some(crate::batch_scheduler::JobResult::Success(_))
            ),
            "{:?}",
            paths[id]
        );
        assert_eq!(saved.states[id], QueueState::Succeeded);
    }
    assert!(matches!(
        report.results.items[unsupported_index],
        Some(crate::batch_scheduler::JobResult::Failure(_))
    ));
    assert_eq!(saved.states[unsupported_id], QueueState::Failed);
    assert_eq!(
        saved.results[unsupported_id]["message"],
        "PNG has unsupported, duplicate or misplaced metadata"
    );
    let depth_name = saved.results[&ids[1]]["outputPath"].as_str().unwrap();
    assert!(depth_name.contains("[src-16bit]"), "{depth_name}");
    for id in &ids {
        assert_eq!(fs::read(&paths[id]).unwrap(), originals[id]);
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn untagged_requires_checkpointed_assumption_and_is_labeled() {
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
    if [&encoder, &decoder, &inspector, &magick]
        .iter()
        .any(|p| !p.is_file())
    {
        return;
    }
    let root = std::env::temp_dir().join(format!("mixed-untagged-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let mut paths = HashMap::new();
    let mut originals = HashMap::new();
    let mut ids = Vec::new();
    for (name, kind) in [("untagged", 0u8), ("tagged", 1), ("conflicting", 2), ("gamma-only", 3)] {
        let path = root.join(format!("{name}.png"));
        {
            let mut file = fs::File::create(&path).unwrap();
            let mut enc = png::Encoder::new(&mut file, 2, 2);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            if kind == 1 {
                enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            }
            if kind == 2 {
                enc.set_source_gamma(png::ScaledFloat::new(0.5));
            }
            if kind == 3 {
                enc.set_source_gamma(png::ScaledFloat::new(0.45455));
                enc.add_text_chunk("Comment".into(), "gamma-only fixture".into()).unwrap();
            }
            enc.write_header()
                .unwrap()
                .write_image_data(&[10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120])
                .unwrap();
        }
        if kind == 3 {
            if let Some(source) = std::env::var_os("JXL_TEST_GAMMA_PNG") {
                fs::copy(source, &path).unwrap();
            }
        }
        let id = uuid::Uuid::new_v4().to_string();
        originals.insert(id.clone(), fs::read(&path).unwrap());
        paths.insert(id.clone(), path);
        ids.push(id);
    }
    let mut v = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    for (key, value) in [
        ("originalAction", json!("keep")),
        ("protectedOriginalAction", json!("keep")),
        ("keepOriginalIfNotSmaller", json!(false)),
        ("outputMode", json!("original")),
        ("existingAction", json!("rename-new")),
        ("appendNames", json!(true)),
        ("filenameColor", json!(true)),
        ("copyOutputCreationTime", json!(false)),
        ("copyOutputModifiedTime", json!(false)),
        ("distance", json!(0)),
        ("effort", json!(4)),
        ("mathMode", json!("modular")),
        ("forceVardct", json!(false)),
        ("encoderThreads", json!(1)),
        ("encoderTimeoutMinutes", json!(1)),
    ] {
        v[key] = value;
    }
    let pt = Tools {
        encoder: &encoder,
        decoder: &decoder,
        inspector: &inspector,
    };
    let jt = JpegTools {
        encoder: &encoder,
        decoder: &decoder,
    };
    let cancel = AtomicBool::new(false);
    for (assume, distance) in [(false, 0), (true, 0), (true, 1)] {
        v["assumeUntaggedSrgb"] = json!(assume);
        v["distance"] = json!(distance);
        v["mathMode"] = json!(if distance == 0 { "modular" } else { "vardct" });
        v["forceVardct"] = json!(distance != 0);
        let settings = Settings::parse(v.clone()).unwrap();
        let checkpoint = root.join(format!("{assume}-{distance}.json"));
        let mut choices = crate::per_file_settings::Choices::default();
        choices.encoding.insert(
            ids[0].clone(),
            Some(crate::per_file_settings::EncodingOverride {
                distance: Some(0.0),
                effort: Some(4),
                output_bit_depth: None,
            }),
        );
        choices.identities.insert(
            ids[0].clone(),
            Some(
                SourceSnapshot::capture(&paths[&ids[0]], &cancel)
                    .unwrap()
                    .identity,
            ),
        );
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
        let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
        assert_eq!(saved.settings["assumeUntaggedSrgb"], json!(assume));
        if assume {
            assert!(matches!(
                report.results.items[0],
                Some(crate::batch_scheduler::JobResult::Success(_))
            ));
            assert_eq!(saved.results[&ids[0]]["sourceColor"], "sRGB-assumed");
            assert!(saved.results[&ids[0]]["outputPath"]
                .as_str()
                .unwrap()
                .contains("[sRGB-assumed]"));
        } else {
            assert!(matches!(
                report.results.items[0],
                Some(crate::batch_scheduler::JobResult::Failure(_))
            ));
        }
        assert!(matches!(
            report.results.items[1],
            Some(crate::batch_scheduler::JobResult::Success(_))
        ));
        assert_eq!(saved.results[&ids[1]]["sourceColor"], "sRGB");
        assert!(saved.results[&ids[1]]["outputPath"]
            .as_str()
            .unwrap()
            .contains("[sRGB]"));
        assert!(matches!(
            report.results.items[2],
            Some(crate::batch_scheduler::JobResult::Failure(_))
        ));
        if assume {
            assert!(matches!(report.results.items[3], Some(crate::batch_scheduler::JobResult::Success(_))), "{:?}", saved.results[&ids[3]]);
            assert_eq!(saved.results[&ids[3]]["sourceColor"], "sRGB-assumed");
        } else {
            assert!(matches!(report.results.items[3], Some(crate::batch_scheduler::JobResult::Failure(_))));
        }
    }
    for (id, path) in &paths {
        assert_eq!(fs::read(path).unwrap(), originals[id]);
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn unsupported_pcx_fails_without_blocking_png_ico_and_jxl() {
    use std::sync::atomic::AtomicBool;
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
    if [&encoder, &decoder, &inspector, &magick]
        .iter()
        .any(|p| !p.is_file())
    {
        return;
    }
    let root = std::env::temp_dir().join(format!("mixed-unsupported-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let png = root.join("same.png");
    {
        let mut file = fs::File::create(&png).unwrap();
        let mut enc = png::Encoder::new(&mut file, 2, 2);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        enc.write_header()
            .unwrap()
            .write_image_data(&[10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120])
            .unwrap();
    }
    let cancel = AtomicBool::new(false);
    let timeout = std::time::Duration::from_secs(30);
    let pcx = root.join("same.pcx");
    let ico = root.join("same.ico");
    let jxl = root.join("same.jxl");
    for output in [&pcx, &ico] {
        crate::process_runner::run_tool(
            &magick,
            &[png.as_os_str().into(), output.as_os_str().into()],
            &cancel,
            timeout,
        )
        .unwrap();
    }
    crate::process_runner::run_tool(
        &encoder,
        &[
            png.as_os_str().into(),
            jxl.as_os_str().into(),
            "--distance=0".into(),
            "--num_threads=1".into(),
        ],
        &cancel,
        timeout,
    )
    .unwrap();
    let mut paths = HashMap::new();
    let mut originals = HashMap::new();
    let mut ids = Vec::new();
    for path in [&png, &pcx, &ico, &jxl] {
        let id = uuid::Uuid::new_v4().to_string();
        originals.insert(id.clone(), fs::read(path).unwrap());
        paths.insert(id.clone(), path.to_owned());
        ids.push(id);
    }
    let mut v = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    for (key, value) in [
        ("originalAction", json!("keep")),
        ("protectedOriginalAction", json!("keep")),
        ("keepOriginalIfNotSmaller", json!(false)),
        ("outputMode", json!("subfolder")),
        ("existingAction", json!("rename-new")),
        ("appendNames", json!(false)),
        ("copyOutputCreationTime", json!(false)),
        ("copyOutputModifiedTime", json!(false)),
        ("distance", json!(0)),
        ("effort", json!(4)),
        ("mathMode", json!("modular")),
        ("forceVardct", json!(false)),
        ("encoderThreads", json!(1)),
        ("encoderTimeoutMinutes", json!(1)),
    ] {
        v[key] = value;
    }
    let settings = Settings::parse(v.clone()).unwrap();
    let pt = Tools {
        encoder: &encoder,
        decoder: &decoder,
        inspector: &inspector,
    };
    let jt = JpegTools {
        encoder: &encoder,
        decoder: &decoder,
    };
    let checkpoint = root.join("checkpoint.json");
    let mut completed = Vec::new();
    let report = run_resolved_observed(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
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
        &cancel,
        |event| {
            if let crate::checkpointed_batch::CheckpointNotice::Result { index, .. } = event {
                completed.push(index);
            }
        },
    )
    .unwrap();
    assert!(matches!(
        report.results.items[1],
        Some(crate::batch_scheduler::JobResult::Failure(_))
    ));
    completed.sort();
    assert_eq!(completed, vec![0, 1, 2, 3]);
    let saved = QueueCheckpoint::new(checkpoint.clone())
        .read()
        .unwrap()
        .unwrap();
    assert!(
        crate::queue_recovery::assess(&fs::read(&checkpoint).unwrap(), &HashMap::new()).is_ok()
    );
    for i in [0, 2, 3] {
        assert!(matches!(
            report.results.items[i],
            Some(crate::batch_scheduler::JobResult::Success(_))
        ));
        assert_eq!(saved.states[&ids[i]], QueueState::Succeeded);
        assert!(Path::new(saved.results[&ids[i]]["outputPath"].as_str().unwrap()).is_file());
    }
    assert_eq!(saved.states[&ids[1]], QueueState::Failed);
    assert_eq!(saved.results[&ids[1]]["status"], "error");
    assert_eq!(saved.results[&ids[1]]["originalAction"], "kept");
    assert!(saved.results[&ids[1]]["message"]
        .as_str()
        .unwrap()
        .contains("not yet supported"));
    assert!(saved.files[1].get("plannedOutput").is_none());
    v["outputMode"] = json!("original");
    let adjacent_settings = Settings::parse(v).unwrap();
    let adjacent_checkpoint = root.join("adjacent.json");
    let adjacent = run_resolved_observed(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        &ids,
        &adjacent_settings,
        &crate::per_file_settings::Choices::default(),
        adjacent_checkpoint.clone(),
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
        adjacent.results.items[0],
        Some(crate::batch_scheduler::JobResult::Success(_))
    ));
    let saved = QueueCheckpoint::new(adjacent_checkpoint.clone())
        .read()
        .unwrap()
        .unwrap();
    assert!(saved.results[&ids[0]]["outputPath"]
        .as_str()
        .unwrap()
        .contains("(1).jxl"));
    assert!(crate::queue_recovery::assess(
        &fs::read(adjacent_checkpoint).unwrap(),
        &HashMap::new()
    )
    .is_ok());
    for id in &ids {
        assert_eq!(fs::read(&paths[id]).unwrap(), originals[id]);
    }
    fs::remove_dir_all(root).unwrap();
}
