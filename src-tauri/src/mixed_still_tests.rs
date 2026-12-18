use super::*;
use std::{collections::HashMap, fs, time::Duration};

#[test]
fn still_rasters_publish_only_verified_composites_and_static_pixels() {
    run_fixtures(false);
}

#[test]
#[ignore = "50 MP end-to-end codec and resource admission test"]
fn still_raster_large_photo() {
    run_fixtures(true);
}

fn run_fixtures(large: bool) {
    let root = std::env::temp_dir().join(format!("jxl-still-[album]-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let magick = bin.join("imagemagick/magick.exe");
    let encoder = bin.join("cjxl.exe");
    let decoder = bin.join("djxl.exe");
    let inspector = bin.join("jxlinfo.exe");
    let tools = Tools {
        encoder: &encoder,
        decoder: &decoder,
        inspector: &inspector,
    };
    let jpeg = JpegTools {
        encoder: &encoder,
        decoder: &decoder,
    };
    let cancel = AtomicBool::new(false);
    let timeout = Duration::from_secs(30);
    let mut fixtures = Vec::new();
    for ext in [
        "psd", "psb", "jp2", "j2k", "pgm", "pbm", "pam", "ppm", "dib", "ico",
    ] {
        let path = root.join(format!("sample-[4]-{ext}.{ext}"));
        let mut args = vec!["-size".into(), "8x8".into(), "xc:red".into()];
        if matches!(ext, "psd" | "psb") {
            args.push("xc:blue".into());
        }
        if ext == "pam" {
            args[2] = "xc:#11223344".into();
        }
        args.extend([
            "-depth".into(),
            if ext == "pam" { "16" } else { "8" }.into(),
            path.as_os_str().into(),
        ]);
        crate::process_runner::run_tool(&magick, &args, &cancel, timeout).unwrap();
        fixtures.push((path, "success"));
    }
    for (name, from) in [
        ("alias.jpc", "sample-[4]-j2k.j2k"),
        ("alias2.j2c", "sample-[4]-j2k.j2k"),
        ("portable.pnm", "sample-[4]-ppm.ppm"),
        ("occupied.ppm", "sample-[4]-ppm.ppm"),
    ] {
        let path = root.join(name);
        fs::copy(root.join(from), &path).unwrap();
        fixtures.push((path, "success"));
    }
    for ext in ["icb", "vda", "VST"] {
        let path = root.join(format!("alias-{ext}.{ext}"));
        let mut tga = vec![0; 18];
        tga[2] = 2;
        tga[12] = 1;
        tga[14] = 1;
        tga[16] = 24;
        tga[17] = 32;
        tga.extend([0, 0, 255]);
        fs::write(&path, tga).unwrap();
        fixtures.push((path, "success"));
    }
    if large {
        fixtures.clear();
        let path = root.join("large.ppm");
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "10000x5000".into(),
                "gradient:red-blue".into(),
                "-depth".into(),
                "8".into(),
                path.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        fixtures.push((path, "success"));
        // A high-entropy image exercises both the old encoded PNG and stage caps.
        let noisy = root.join("noisy.ppm");
        {
            use std::io::Write;
            let mut file = fs::File::create(&noisy).unwrap();
            file.write_all(b"P6\n6000 5000\n255\n").unwrap();
            let mut state = 12345u32;
            let mut block = vec![0; 900_000];
            for word in block.chunks_exact_mut(4) {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                word.copy_from_slice(&state.to_le_bytes());
            }
            for _ in 0..100 {
                file.write_all(&block).unwrap();
            }
        }
        fixtures.push((noisy, "success"));
    }
    let occupied = root.join("converted/occupied.jxl");
    fs::create_dir(occupied.parent().unwrap()).unwrap();
    fs::write(&occupied, b"existing").unwrap();
    let mut hdr = fs::read(root.join("sample-[4]-psd.psd")).unwrap();
    let mut placeholder = hdr.clone();
    assert_eq!(&placeholder[26..34], &[0; 8]);
    placeholder[30..34].copy_from_slice(&18u32.to_be_bytes());
    placeholder.splice(34..34, *b"8BIM\x04\x21\0\0\0\0\0\x05\0\0\0\x01\0\0");
    hdr[23] = 32;
    let mut signed = fs::read(root.join("sample-[4]-j2k.j2k")).unwrap();
    let concatenated = signed.repeat(2);
    signed[42] |= 0x80;
    for (name, data) in [
        (
            "multi.ico",
            fs::read(root.join("sample-[4]-ico.ico")).unwrap().repeat(2),
        ),
        ("invalid.dib", vec![0; 40]),
        ("too-large.ppm", b"P6\n10000 10000\n255\nabc".to_vec()),
        ("hdr.psd", hdr),
        ("placeholder.psd", placeholder),
        ("signed.j2k", signed),
        ("concatenated.j2k", concatenated),
        (
            "multiple.pnm",
            b"P6\n1 1\n255\nabcP6\n1 1\n255\ndef".to_vec(),
        ),
        ("float.pnm", b"PF\n1 1\n-1\nabcdefghijkl".to_vec()),
        (
            "ambiguous.pam",
            b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE CMYK\nENDHDR\n1234".to_vec(),
        ),
    ] {
        let path = root.join(name);
        fs::write(&path, data).unwrap();
        fixtures.push((path, "error"));
    }
    let mut v = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    for (key, value) in [
        ("originalAction", json!("keep")),
        ("protectedOriginalAction", json!("keep")),
        ("outputMode", json!("subfolder")),
        ("subfolder", json!("converted")),
        ("existingAction", json!("rename-new")),
        ("appendNames", json!(false)),
        ("distance", json!(0)),
        ("mathMode", json!("modular")),
        ("forceVardct", json!(false)),
        ("encoderThreads", json!(1)),
        ("assumeUntaggedSrgb", json!(true)),
    ] {
        v[key] = value;
    }
    let ids: Vec<_> = fixtures
        .iter()
        .map(|_| uuid::Uuid::new_v4().to_string())
        .collect();
    let paths: HashMap<_, _> = ids
        .iter()
        .cloned()
        .zip(fixtures.iter().map(|(p, _)| p.clone()))
        .collect();
    let originals: Vec<_> = fixtures.iter().map(|(p, _)| fs::read(p).unwrap()).collect();
    let checkpoint = root.join("queue.json");
    run_resolved(
        |id| Ok(paths[id].clone()),
        &ids,
        &Settings::parse(v).unwrap(),
        checkpoint.clone(),
        &root.join("journal"),
        &root,
        &magick,
        &tools,
        &jpeg,
        &BatchControl::new(),
        &cancel,
        |_| {},
    )
    .unwrap();
    let saved = QueueCheckpoint::new(checkpoint.clone())
        .read()
        .unwrap()
        .unwrap();
    for (i, (path, status)) in fixtures.iter().enumerate() {
        let result = &saved.results[&ids[i]];
        assert_eq!(fs::read(path).unwrap(), originals[i]);
        assert_eq!(result["status"], *status, "{}: {result}", path.display());
        if *status == "success" {
            let output = PathBuf::from(result["outputPath"].as_str().unwrap());
            assert!(output.is_file() && output != occupied);
            if large && i == 1 {
                assert!(fs::metadata(&output).unwrap().len() > 80 * 1024 * 1024);
            }
            if !large && i < 2 {
                let pixels = crate::process_runner::run_tool_binary(
                    &magick,
                    &[
                        output.as_os_str().into(),
                        "-depth".into(),
                        "8".into(),
                        "RGB:-".into(),
                    ],
                    &cancel,
                    timeout,
                    256,
                )
                .unwrap();
                assert_eq!(pixels, [255, 0, 0].repeat(64));
            }
        } else {
            assert!(!root
                .join("converted")
                .join(path.file_stem().unwrap())
                .with_extension("jxl")
                .exists());
        }
    }
    assert_eq!(fs::read(occupied).unwrap(), b"existing");
    crate::queue_recovery::assess(&fs::read(checkpoint).unwrap(), &HashMap::new()).unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn still_raster_rejects_changed_or_cancelled_input_before_staging() {
    let root = std::env::temp_dir().join(format!("jxl-still-guard-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let source = root.join("gray.pgm");
    fs::write(&source, b"P5\n1 1\n255\nA").unwrap();
    let cancel = AtomicBool::new(false);
    let job = crate::still_batch::StillJob {
        id: uuid::Uuid::new_v4().to_string(),
        expected_identity: SourceSnapshot::capture(&source, &cancel).unwrap().identity,
        source: source.clone(),
        destination: root.join("gray.jxl"),
        journal_dir: root.join("journal"),
        scratch_root: root.clone(),
    };
    let tools = Tools {
        encoder: Path::new("unused"),
        decoder: Path::new("unused"),
        inspector: Path::new("unused"),
    };
    let convert = || {
        crate::pixel_conversion::still::convert(
            &job,
            &tools,
            &crate::pixel_conversion::PngEncoding::default(),
            &cancel,
            Duration::from_secs(10),
            |_| panic!("unexpected reservation"),
        )
    };
    cancel.store(true, Ordering::Release);
    assert_eq!(convert().err().unwrap().kind(), io::ErrorKind::Interrupted);
    cancel.store(false, Ordering::Release);
    fs::write(&source, b"P5\n1 1\n255\nB").unwrap();
    assert!(convert()
        .err()
        .unwrap()
        .to_string()
        .contains("changed since"));
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}
