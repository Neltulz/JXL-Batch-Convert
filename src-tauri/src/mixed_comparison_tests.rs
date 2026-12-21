use super::*;
use crate::per_file_settings::Choices;
use std::{fs, time::Duration};

fn run_comparison(
    root: &Path,
    sources: &[PathBuf],
    raw: serde_json::Value,
) -> Vec<serde_json::Value> {
    run_with_override(root, sources, raw, None)
}

fn run_with_override(
    root: &Path,
    sources: &[PathBuf],
    raw: serde_json::Value,
    per_file: Option<crate::per_file_settings::EncodingOverride>,
) -> Vec<serde_json::Value> {
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let ids: Vec<_> = sources
        .iter()
        .map(|_| uuid::Uuid::new_v4().to_string())
        .collect();
    let tools = Tools {
        encoder: &bin.join("cjxl.exe"),
        decoder: &bin.join("djxl.exe"),
        inspector: &bin.join("jxlinfo.exe"),
    };
    let jpeg = JpegTools {
        encoder: tools.encoder,
        decoder: tools.decoder,
    };
    let checkpoint = root.join("comparison.json");
    let threshold = raw["compareLosslessThresholdPercent"].as_u64().unwrap();
    let distance = per_file
        .as_ref()
        .and_then(|v| v.distance)
        .unwrap_or(raw["distance"].as_f64().unwrap());
    let mut choices = Choices::default();
    if let Some(overrides) = per_file {
        let identity = SourceSnapshot::capture(&sources[0], &AtomicBool::new(false))
            .unwrap()
            .identity;
        choices.encoding.insert(ids[0].clone(), Some(overrides));
        choices.identities.insert(ids[0].clone(), Some(identity));
    }
    let pixel_enabled = raw["compareNearLossless"] == true;
    let settings = Settings::parse(raw).unwrap();
    let before: Vec<_> = sources.iter().map(|p| fs::read(p).unwrap()).collect();
    run_resolved_observed(
        |id| Ok(sources[ids.iter().position(|v| v == id).unwrap()].clone()),
        &ids,
        &settings,
        &choices,
        checkpoint.clone(),
        &root.join("journal"),
        root,
        &bin.join("imagemagick/magick.exe"),
        &tools,
        &jpeg,
        &BatchControl::new(),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let saved = QueueCheckpoint::new(checkpoint.clone())
        .read()
        .unwrap()
        .unwrap();
    for (i, path) in sources.iter().enumerate() {
        assert_eq!(fs::read(path).unwrap(), before[i]);
        let result = &saved.results[&ids[i]];
        if result["status"] == "success" {
            let file = saved.files.iter().find(|f| f["id"] == ids[i]).unwrap();
            assert_eq!(file["plannedOutput"], result["outputPath"]);
            assert_eq!(result["originalAction"], "kept");
            let near = result["nearLosslessBytes"].as_u64().unwrap();
            let output = Path::new(result["outputPath"].as_str().unwrap());
            if let Some(bytes) = result["jpegTranscodeBytes"].as_u64() {
                let pixel = result["pixelLosslessBytes"].as_u64();
                assert_eq!(pixel.is_some(), pixel_enabled);
                let smallest = near.min(pixel.unwrap_or(near)).min(bytes);
                let limit = smallest + smallest * threshold / 100;
                if bytes <= limit {
                    assert_eq!(result["encoding"], "jpeg-transcode");
                    assert_eq!(result["comparisonWon"], true);
                    assert_eq!(result["fallback"], false);
                    assert_eq!(result["effort"], 7);
                    assert_eq!(file["jpegTranscodeOutput"], result["outputPath"]);
                    assert_eq!(fs::metadata(output).unwrap().len(), bytes);
                    let cancel = AtomicBool::new(false);
                    let source = SourceSnapshot::capture(path, &cancel).unwrap();
                    assert!(crate::jpeg_reconstruction::verify(
                        output,
                        tools.decoder,
                        &source.identity,
                        &cancel,
                        Duration::from_secs(30)
                    )
                    .unwrap());
                    continue;
                }
                if pixel.is_none() {
                    assert_eq!(result["encoding"], "lossy-jfif");
                    assert_eq!(result["comparisonWon"], false);
                    assert_eq!(fs::metadata(output).unwrap().len(), near);
                    continue;
                }
            }
            let exact = result["pixelLosslessBytes"].as_u64().unwrap();
            let prefer_exact = exact <= near + near * threshold / 100;
            assert_eq!(
                fs::metadata(output).unwrap().len(),
                if prefer_exact { exact } else { near }
            );
            assert_eq!(result["comparisonWon"], prefer_exact);
            assert_eq!(result["encoding"] == "pixel-lossless", prefer_exact);
            assert_eq!(
                result["distance"].as_f64().unwrap(),
                if prefer_exact { 0.0 } else { distance }
            );
            if prefer_exact {
                assert_eq!(file["losslessOutput"], result["outputPath"]);
            }
        }
    }
    assert!(
        crate::queue_recovery::assess(&fs::read(checkpoint).unwrap(), &Default::default()).is_ok()
    );
    ids.iter().map(|id| saved.results[id].clone()).collect()
}

fn options() -> serde_json::Value {
    let mut raw = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    raw["preset"] = json!("near-lossless");
    raw["distance"] = json!(0.1);
    raw["effort"] = json!(7);
    raw["compareNearLossless"] = json!(true);
    raw["compareJpegTranscode"] = json!(false);
    raw["forceVardct"] = json!(true);
    raw["mathMode"] = json!("vardct");
    raw["originalAction"] = json!("keep");
    raw["protectedOriginalAction"] = json!("keep");
    raw
}

#[test]
fn normalized_jpeg_skips_pixel_lossless_but_keeps_byte_exact_comparison() {
    use crate::{
        batch_scheduler::JobResult, checkpointed_batch::Completed, mixed_batch::MixedReceipt,
    };
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
    let magick = bin.join("imagemagick/magick.exe");
    let approved = bin.join("imagemagick/sRGB.icc");
    let tools = Tools {
        encoder: &bin.join("cjxl.exe"),
        decoder: &bin.join("djxl.exe"),
        inspector: &bin.join("jxlinfo.exe"),
    };
    let jpeg = JpegTools { encoder: tools.encoder, decoder: tools.decoder };
    let cancel = AtomicBool::new(false);
    let root = std::env::temp_dir().join(format!("jxl-icc-compare-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    // A zero ICC v4 profile ID is permitted. This gives us a valid, distinct
    // profile without relying on a system-installed profile or user photo.
    let mut icc = fs::read(&approved).unwrap();
    icc[84..100].fill(0);
    let alternate = root.join("alternate.icc");
    fs::write(&alternate, icc).unwrap();
    for transcode in [false, true] {
        let dir = root.join(format!("transcode-{transcode}"));
        fs::create_dir(&dir).unwrap();
        let source = dir.join("photo.jpg");
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(), "96x64".into(), "gradient:red-blue".into(),
                "-profile".into(), alternate.as_os_str().into(), source.as_os_str().into(),
            ],
            &cancel, Duration::from_secs(30),
        ).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let photo = crate::jpeg_icc::inspect_photo(&source, &approved).unwrap();
        assert!(photo.normalize_profile && photo.ancillary_metadata);
        let mut raw = options();
        raw["compareJpegTranscode"] = json!(transcode);
        raw["jpegFallback"] = json!(false);
        let id = uuid::Uuid::new_v4().to_string();
        let checkpoint = dir.join("queue.json");
        let report = run_resolved_observed(
            |_| Ok(source.clone()), std::slice::from_ref(&id), &Settings::parse(raw).unwrap(),
            &Choices::default(), checkpoint.clone(), &dir.join("journal"), &dir,
            &magick, &tools, &jpeg, &BatchControl::new(), &cancel, |_| {},
        ).unwrap();
        let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
        let record = &saved.results[&id];
        assert_eq!(record["status"], "success", "{record}");
        assert_eq!(record["originalAction"], "kept");
        assert!(record.get("pixelLosslessBytes").is_none());
        assert_eq!(record["jpegTranscodeBytes"].as_u64().is_some_and(|v| v > 0), transcode);
        let output = Path::new(record["outputPath"].as_str().unwrap());
        assert!(output.is_file());
        assert!(!output.file_name().unwrap().to_string_lossy().contains("pixel lossless"));
        assert_eq!(saved.files[0]["plannedOutput"], record["outputPath"]);
        let Some(JobResult::Success(Completed::Success(receipt))) = &report.results.items[0] else {
            panic!("missing conversion receipt");
        };
        match receipt {
            MixedReceipt::LossyJfif(Some(receipt)) => {
                assert!(receipt.ancillary_metadata);
                assert_eq!(record["encoding"], "lossy-jfif");
                assert_eq!(record["sourceColor"], "ICC converted to sRGB");
                assert_eq!(record["distance"], 0.1);
                assert_ne!(record["comparisonWon"], true);
            }
            MixedReceipt::JpegComparison(_) if transcode => {
                assert_eq!(record["encoding"], "jpeg-transcode");
                assert!(crate::jpeg_reconstruction::verify(
                    output, tools.decoder, &snapshot.identity, &cancel, Duration::from_secs(30),
                ).unwrap());
            }
            _ => panic!("unexpected lossless claim or original-action receipt: {record}"),
        }
        snapshot.assert_unchanged(&cancel).unwrap();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn real_near_comparison_mixed_formats_publishes_one_verified_output_per_file() {
    let root = std::env::temp_dir().join(format!("jxl-compare-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let run = |tool: &str, args: &[&str], path: &Path| {
        let mut args: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
        args.push(path.as_os_str().to_owned());
        crate::process_runner::run_tool(
            &bin.join(tool),
            &args,
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
    };
    let mut sources = Vec::new();
    for ext in [
        "jpg", "webp", "ppm", "psd", "psb", "jp2", "j2k", "pgm", "pbm", "pam", "dib", "ico",
    ] {
        let path = root.join(format!("real-{ext}.{ext}"));
        let mut args = vec!["-size", "8x8", "xc:red"];
        if matches!(ext, "psd" | "psb") {
            args.push("xc:blue");
        }
        if ext == "webp" {
            args.extend(["-define", "webp:lossless=true"]);
        }
        args.extend(["-depth", "8"]);
        run("imagemagick/magick.exe", &args, &path);
        sources.push(path);
    }
    let iff = root.join("rgb.iff");
    run(
        "oiiotool.exe",
        &[
            root.join("real-ppm.ppm").to_str().unwrap(),
            "-d",
            "uint8",
            "--compression",
            "none",
            "-o",
        ],
        &iff,
    );
    sources.push(iff);
    let progressive = root.join("progressive.jpeg");
    run(
        "imagemagick/magick.exe",
        &["-size", "32x20", "gradient:red-blue", "-interlace", "plane"],
        &progressive,
    );
    sources.push(progressive);
    let photo = root.join("photo.jpg");
    run(
        "imagemagick/magick.exe",
        &[
            "-size",
            "32x20",
            "gradient:red-blue",
            "-profile",
            bin.join("imagemagick/sRGB.icc").to_str().unwrap(),
        ],
        &photo,
    );
    fs::rename(&photo, photo.with_extension("jfif")).unwrap();
    sources.push(photo.with_extension("jfif"));
    let bmp = root.join("bitmap.bmp");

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
    fs::write(&bmp, &bytes).unwrap();

    sources.push(bmp);
    let tga = root.join("targa.tga");

    let mut bytes = vec![0u8; 18];
    bytes[2] = 2;
    bytes[12] = 2;
    bytes[14] = 1;
    bytes[16] = 24;
    bytes[17] = 0x20;
    bytes.extend_from_slice(&[3, 2, 1, 6, 5, 4]);
    fs::write(&tga, &bytes).unwrap();

    sources.push(tga);
    let tiff = root.join("high.tiff");
    tiff::encoder::TiffEncoder::new(fs::File::create(&tiff).unwrap())
        .unwrap()
        .write_image::<tiff::encoder::colortype::RGB16>(2, 1, &[65535, 0, 0, 0, 32768, 0])
        .unwrap();
    sources.push(tiff);
    let heic = root.join("chroma.heic");
    fs::write(
        &heic,
        include_bytes!("../../tests/fixtures/heic/chroma-444.heic"),
    )
    .unwrap();
    sources.push(heic);
    let exr = root.join("linear.exr");
    run(
        "oiiotool.exe",
        &[
            "--create",
            "2x2",
            "3",
            "--fill:color=0.125,0.5,0.75",
            "2x2",
            "-d",
            "half",
            "-o",
        ],
        &exr,
    );
    sources.push(exr);
    let png = root.join("input.png");
    let mut encoder = png::Encoder::new(fs::File::create(&png).unwrap(), 16, 16);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&[128; 768])
        .unwrap();
    let avif = root.join("ten.avif");
    run(
        "avifenc.exe",
        &["--depth", "10", "--cicp", "1/13/1", png.to_str().unwrap()],
        &avif,
    );
    sources.push(avif);
    let jxl = root.join("reencode.jxl");
    run("cjxl.exe", &["--distance=0", png.to_str().unwrap()], &jxl);
    let lossy_jxl = root.join("lossy-input.jxl");
    run("cjxl.exe", &[png.to_str().unwrap()], &lossy_jxl);
    sources.extend([png, jxl, lossy_jxl]);
    for (depth, bits) in [(png::BitDepth::Eight, 8), (png::BitDepth::Sixteen, 16)] {
        let input = root.join(format!("alpha{bits}.png"));
        let mut encoder = png::Encoder::new(fs::File::create(&input).unwrap(), 16, 16);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(depth);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&vec![128; 16 * 16 * 4 * bits / 8])
            .unwrap();
        let jxl = input.with_extension("jxl");
        run(
            "cjxl.exe",
            &["--container=1", input.to_str().unwrap()],
            &jxl,
        );
        let inspect = |path: &Path| {
            let output = crate::process_runner::run_tool(
                &bin.join("jxlinfo.exe"),
                &["-v".into(), path.as_os_str().into()],
                &AtomicBool::new(false),
                Duration::from_secs(10),
            )
            .unwrap();
            format!("{}\n{}", output.stdout, output.stderr)
        };
        let report = inspect(&jxl);
        assert!(report.contains("type: Alpha"));
        assert!(crate::verification::jxl_can_use_reference_png(&report));
        // Insert genuine XML metadata after the signature and ftyp boxes.
        let mut bytes = fs::read(&jxl).unwrap();
        assert_eq!(&bytes[16..20], b"ftyp");
        let offset = 12 + u32::from_be_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let xml = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"/>"#;
        let mut metadata = ((xml.len() + 8) as u32).to_be_bytes().to_vec();
        metadata.extend_from_slice(b"xml ");
        metadata.extend_from_slice(xml);
        bytes.splice(offset..offset, metadata);
        let tagged = root.join(format!("tagged-{bits}.jxl"));
        fs::write(&tagged, bytes).unwrap();
        let report = inspect(&tagged);
        assert!(report.contains("xml  metadata"));
        assert!(!crate::verification::jxl_can_use_reference_png(&report));
        sources.push(jxl);
    }
    let noisy = root.join("texture.ppm");
    let mut data = b"P6\n128 128\n255\n".to_vec();
    let mut seed = 237u32;
    for _ in 0..128 * 128 * 3 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        data.push((seed >> 24) as u8);
    }
    fs::write(&noisy, data).unwrap();
    sources.push(noisy);
    for (input, alias) in [
        ("real-jpg.jpg", "alias.jpe"),
        ("real-ppm.ppm", "alias.pnm"),
        ("real-j2k.j2k", "alias.j2c"),
        ("real-j2k.j2k", "alias.jpc"),
        ("targa.tga", "alias.icb"),
        ("targa.tga", "alias.vda"),
        ("targa.tga", "alias.vst"),
        ("high.tiff", "alias.tif"),
        ("chroma.heic", "alias.heif"),
    ] {
        let path = root.join(alias);
        fs::copy(root.join(input), &path).unwrap();
        sources.push(path);
    }
    let gif = root.join("static.gif");
    fs::write(&gif, super::mixed_gif_tests::fixture(&[0, 1])).unwrap();
    let settings = Settings::parse(options()).unwrap();
    let occupied = crate::mixed_output_plan::pixel_lossless_base(
        &gif,
        &settings,
        None,
        Path::new(""),
        None,
        None,
    )
    .unwrap();
    fs::create_dir_all(occupied.parent().unwrap()).unwrap();
    fs::write(&occupied, b"existing").unwrap();
    sources.push(gif);
    let mut animated = super::mixed_gif_tests::fixture(&[0, 1]);
    animated.pop();
    animated.extend_from_slice(&super::mixed_gif_tests::fixture(&[1, 0])[19..]);
    let invalid = root.join("animation.gif");
    fs::write(&invalid, animated).unwrap();
    sources.push(invalid);
    let results = run_comparison(&root, &sources, options());
    assert_eq!(results.last().unwrap()["status"], "error");
    let good = &results[..results.len() - 1];
    let failures: Vec<_> = good.iter().filter(|r| r["status"] != "success").collect();
    assert!(failures.is_empty(), "{failures:?}");
    assert!(good.iter().any(|r| r["comparisonWon"] == true));
    assert!(
        good.iter().any(|r| r["comparisonWon"] == false),
        "missing near-lossless win"
    );
    for r in good {
        let filename = r["outputPath"].as_str().unwrap();
        assert_eq!(
            filename.contains("pixel lossless"),
            r["comparisonWon"] == true,
            "{r}"
        );
        assert!(!filename.contains("JPEG transcode"));
        if filename.contains("ten [") {
            assert!(filename.contains("src-10bit"));
        }
    }
    assert_eq!(fs::read(&occupied).unwrap(), b"existing");
    assert_eq!(
        fs::read_dir(occupied.parent().unwrap()).unwrap().count(),
        good.len() + 1
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn default_vardct_compares_pixel_lossless_without_a_near_lossless_preset() {
    let root = std::env::temp_dir().join(format!("jxl-compare-default-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let path = root.join("default.png");
    {
        let mut encoder = png::Encoder::new(fs::File::create(&path).unwrap(), 32, 32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[100; 32 * 32 * 3])
            .unwrap();
    }
    let mut raw = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    raw["compareNearLossless"] = json!(true);
    raw["compareLosslessThresholdPercent"] = json!(5);
    raw["originalAction"] = json!("keep");
    raw["protectedOriginalAction"] = json!("keep");
    let results = run_comparison(&root, &[path], raw);
    assert_eq!(results[0]["status"], "success", "{results:?}");
    assert_eq!(results[0]["compareLosslessThresholdPercent"], 5);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn real_near_comparison_profiled_jxr_can_share_one_destination() {
    let root = std::env::temp_dir().join(format!("jxl-compare-jxr-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let source = root.join("profile.jxr");
    fs::write(
        &source,
        include_bytes!("../../tests/fixtures/jxr/profile8.jxr"),
    )
    .unwrap();
    let mut raw = options();
    raw["outputMode"] = json!("original");
    raw["existingAction"] = json!("skip");
    raw["appendNames"] = json!(false);
    let wdp = root.join("second.wdp");
    let hdp = root.join("third.hdp");
    fs::copy(&source, &wdp).unwrap();
    fs::copy(&source, &hdp).unwrap();
    let results = run_comparison(&root, &[source.clone(), wdp, hdp], raw);
    assert!(
        results.iter().all(|r| r["status"] == "success"),
        "{results:?}"
    );
    assert_eq!(results[0]["status"], "success", "{results:?}");
    assert_eq!(
        results[0]["outputPath"],
        json!(source.with_extension("jxl"))
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn real_near_comparison_only_applies_collision_policy_to_winning_alternate() {
    for action in ["skip", "overwrite", "rename-old"] {
        let root =
            std::env::temp_dir().join(format!("jxl-compare-collision-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let gif = root.join("existing.gif");
        fs::write(&gif, super::mixed_gif_tests::fixture(&[0, 1])).unwrap();
        let mut raw = options();
        raw["existingAction"] = json!(action);
        let settings = Settings::parse(raw.clone()).unwrap();
        let near = crate::mixed_output_plan::base(&gif, &settings, None).unwrap();
        let exact = crate::mixed_output_plan::pixel_lossless_base(
            &gif,
            &settings,
            None,
            Path::new(""),
            None,
            None,
        )
        .unwrap();
        fs::create_dir_all(exact.parent().unwrap()).unwrap();
        fs::write(&exact, b"previous exact output").unwrap();
        if action != "skip" {
            fs::write(&near, b"previous near output").unwrap();
        }
        let results = run_comparison(&root, &[gif], raw);
        if action == "skip" {
            assert_eq!(results[0]["status"], "skipped", "{results:?}");
            assert_eq!(fs::read(&exact).unwrap(), b"previous exact output");
            assert!(!near.exists());
        } else {
            assert_eq!(results[0]["comparisonWon"], true, "{results:?}");
            assert_eq!(fs::read(&near).unwrap(), b"previous near output");
            assert_ne!(fs::read(&exact).unwrap(), b"previous exact output");
            if action == "rename-old" {
                assert_eq!(
                    fs::read(exact.with_extension("old.jxl")).unwrap(),
                    b"previous exact output"
                );
            }
        }
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn jpeg_comparison_verifies_transcode_with_and_without_pixel_candidate() {
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    for (pixel, action, names) in [
        (false, "rename-new", true),
        (true, "skip", true),
        (true, "rename-old", true),
        (true, "rename-new", false),
    ] {
        let root = std::env::temp_dir().join(format!("jpeg-compare-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("sample.jpg");
        crate::process_runner::run_tool(
            &bin.join("imagemagick/magick.exe"),
            &[
                "-size".into(),
                "64x64".into(),
                "xc:red".into(),
                "-seed".into(),
                "42".into(),
                "+noise".into(),
                "Random".into(),
                "-strip".into(),
                "-quality".into(),
                "1".into(),
                source.as_os_str().to_owned(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let mut raw = options();
        raw["compareJpegTranscode"] = json!(true);
        raw["compareNearLossless"] = json!(pixel);
        raw["compareLosslessThresholdPercent"] = json!(10);
        raw["outputMode"] = json!("original");
        raw["existingAction"] = json!(action);
        raw["appendNames"] = json!(names);
        raw["forceVardct"] = json!(false);
        raw["distance"] = json!(0);
        let target = root.join("sample [JPEG transcode e7].jxl");
        if names {
            fs::write(&target, b"existing").unwrap();
        }
        let results = run_with_override(
            &root,
            &[source.clone()],
            raw,
            Some(crate::per_file_settings::EncodingOverride {
                distance: Some(0.1),
                effort: Some(5),
                output_bit_depth: Some(json!(8)),
            }),
        );
        let result = &results[0];
        if action == "skip" {
            assert_eq!(result["status"], "skipped", "{result}");
        } else {
            assert_eq!(result["encoding"], "jpeg-transcode", "{result}");
            assert!(result["jpegTranscodeBytes"].is_number());
            if !names {
                assert_eq!(result["outputPath"], json!(source.with_extension("jxl")));
            }
        }
        if names {
            let previous = if action == "rename-old" {
                target.with_extension("old.jxl")
            } else {
                target
            };
            assert_eq!(fs::read(previous).unwrap(), b"existing");
        }
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn jpeg_comparison_does_not_replace_a_smaller_pixel_winner_or_its_occupied_alternate() {
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    for pixel in [true, false] {
        let root = std::env::temp_dir().join(format!("jpeg-pixels-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let path = root.join("flat.jfif");
        crate::process_runner::run_tool(
            &bin.join("imagemagick/magick.exe"),
            &[
                "-size".into(),
                "128x128".into(),
                "xc:red".into(),
                "-strip".into(),
                format!("JPEG:{}", path.display()).into(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let mut raw = options();
        raw["compareJpegTranscode"] = json!(true);
        raw["compareNearLossless"] = json!(pixel);
        raw["compareLosslessThresholdPercent"] = json!(0);
        raw["outputMode"] = json!("original");
        raw["existingAction"] = json!("skip");
        raw["encoderThreads"] = json!(1);
        let sentinel = root.join("flat [JPEG transcode e7].jxl");
        fs::write(&sentinel, b"existing").unwrap();
        let results = run_comparison(&root, &[path], raw);
        assert_eq!(results[0]["status"], "success", "{results:?}");
        assert!(results[0]["jpegTranscodeBytes"].is_number());
        assert_ne!(results[0]["encoding"], "jpeg-transcode", "{results:?}");
        assert_eq!(fs::read(sentinel).unwrap(), b"existing");
        fs::remove_dir_all(root).unwrap();
    }
}
