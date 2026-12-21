use super::*;
use std::{collections::HashMap, fs, time::Duration};
#[test]
fn lossy_jfif_is_checkpointed_and_other_jfif_requests_review() {
    check_mixed_lossy(false, false, false);
}
#[test]
fn progressive_jfif_is_checkpointed_and_metadata_still_requires_review() {
    check_mixed_lossy(true, false, false);
}
#[test]
fn oriented_srgb_photo_is_checkpointed_and_ambiguous_metadata_requires_review() {
    check_mixed_lossy(false, true, false);
}
#[test]
fn supported_jpeg_override_replaces_unsupported_global_effort() {
    check_mixed_lossy(false, false, true);
}
fn check_mixed_lossy(progressive: bool, photo: bool, override_global_effort: bool) {
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let magick = bin.join("imagemagick/magick.exe");
    let encoder = bin.join("cjxl.exe");
    let decoder = bin.join("djxl.exe");
    let inspector = bin.join("jxlinfo.exe");
    if [&magick, &encoder, &decoder, &inspector]
        .iter()
        .any(|p| !p.is_file())
    {
        return;
    }
    let root = std::env::temp_dir().join(format!("mixed-lossy-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let good = root.join("good.jpg");
    let bad = root.join("complex.jpg");
    let cancel = AtomicBool::new(false);
    let mut args: Vec<std::ffi::OsString> = vec![
        "-size".into(),
        "32x20".into(),
        "gradient:red-blue".into(),
        "-interlace".into(),
        if progressive { "plane" } else { "none" }.into(),
    ];
    if photo {
        args.push("-profile".into());
        args.push(bin.join("imagemagick/sRGB.icc").into_os_string());
    }
    args.push(good.as_os_str().into());
    crate::process_runner::run_tool(&magick, &args, &cancel, Duration::from_secs(30)).unwrap();
    if photo {
        let exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let mut bytes = fs::read(&good).unwrap();
        let mut segment = vec![0xff, 0xe1];
        segment.extend(((exif.len() + 2) as u16).to_be_bytes());
        segment.extend(exif);
        bytes.splice(2..2, segment);
        fs::write(&good, bytes).unwrap();
    }
    let before = fs::read(&good).unwrap();
    let mut complex = before.clone();
    complex.splice(2..2, [0xff, 0xe1, 0, 2]);
    fs::write(&bad, &complex).unwrap();
    let a = uuid::Uuid::new_v4().to_string();
    let b = uuid::Uuid::new_v4().to_string();
    let paths: HashMap<_, _> = [(a.clone(), good.clone()), (b.clone(), bad.clone())].into();
    let ids = vec![a.clone(), b.clone()];
    let mut s = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    s["compareNearLossless"] = json!(false);
    s["compareJpegTranscode"] = json!(false);
    s["originalAction"] = json!("keep");
    s["protectedOriginalAction"] = json!("keep");
    s["keepOriginalIfNotSmaller"] = json!(true);
    s["outputMode"] = json!("original");
    s["existingAction"] = json!("rename-new");
    s["appendNames"] = json!(false);
    s["copyOutputCreationTime"] = json!(false);
    s["copyOutputModifiedTime"] = json!(false);
    s["distance"] = json!(1.0);
    s["effort"] = json!(if override_global_effort { 10 } else { 4 });
    s["mathMode"] = json!("vardct");
    s["forceVardct"] = json!(true);
    s["encoderThreads"] = json!(1);
    s["encoderTimeoutMinutes"] = json!(1);
    s["jpegFallback"] = json!(false);
    s["assumeUntaggedSrgb"] = json!(true);
    let settings = Settings::parse(s.clone()).unwrap();
    let checkpoint = root.join("checkpoint.json");
    let pt = Tools {
        encoder: &encoder,
        decoder: &decoder,
        inspector: &inspector,
    };
    let jt = JpegTools {
        encoder: &encoder,
        decoder: &decoder,
    };
    let mut choices = crate::per_file_settings::Choices::default();
    choices.encoding.insert(
        a.clone(),
        Some(crate::per_file_settings::EncodingOverride {
            distance: Some(1.7),
            effort: Some(5),
            output_bit_depth: None,
        }),
    );
    choices.identities.insert(
        a.clone(),
        Some(
            crate::source_identity::SourceSnapshot::capture(&good, &cancel)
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
        |event| {
            if matches!(
                event,
                crate::checkpointed_batch::CheckpointNotice::Progress(BatchEvent::Started { .. })
            ) {
                fs::write(good.with_extension("jxl"), b"sentinel").unwrap();
            }
        },
    )
    .unwrap();
    let Some(crate::batch_scheduler::JobResult::Success(
        crate::checkpointed_batch::Completed::Success(crate::mixed_batch::MixedReceipt::LossyJfif(
            Some(receipt),
        )),
    )) = &report.results.items[0]
    else {
        panic!("missing lossy receipt")
    };
    let review = crate::output_commit::review_intent(&receipt.intent_path).unwrap();
    assert_eq!(
        review.intent.encoding_evidence,
        Some(crate::output_commit::EncodingEvidence::LossyPixels)
    );
    let saved = QueueCheckpoint::new(checkpoint.clone())
        .read()
        .unwrap()
        .unwrap();
    assert!(crate::queue_recovery::assess(&fs::read(checkpoint).unwrap(), &HashMap::new()).is_ok());
    assert_eq!(saved.states[&a], QueueState::Succeeded);
    assert_eq!(saved.results[&a]["encoding"], "lossy-jfif");
    assert_eq!(saved.results[&a]["distance"], 1.7);
    assert_eq!(saved.results[&a]["effort"], 5);
    assert_eq!(
        saved.files[0]["reviewedChoices"]["encoding"]["distance"],
        1.7
    );
    assert_eq!(saved.results[&a]["originalAction"], "kept");
    let actual = PathBuf::from(saved.results[&a]["outputPath"].as_str().unwrap());
    assert_eq!(fs::read(good.with_extension("jxl")).unwrap(), b"sentinel");
    assert_ne!(actual, good.with_extension("jxl"));
    assert_eq!(
        saved.files[0]["plannedOutput"],
        actual.to_string_lossy().as_ref()
    );
    let output_bytes = fs::metadata(actual).unwrap().len();
    assert_eq!(saved.results[&a]["inputBytes"], before.len() as u64);
    assert_eq!(saved.results[&a]["outputBytes"], output_bytes);
    assert_eq!(
        saved.results[&a]["outputNotSmaller"],
        output_bytes >= before.len() as u64
    );
    assert_eq!(
        saved.results[&a]["keepOriginalIfNotSmallerMatched"],
        output_bytes >= before.len() as u64
    );
    assert_eq!(saved.states[&b], QueueState::Failed);
    assert_eq!(saved.results[&b]["status"], "error");
    assert_eq!(
        saved.results[&b]["message"],
        if override_global_effort {
            "Lossy JFIF settings are not supported"
        } else {
            "JFIF layout or metadata needs review: Unsupported JPEG APP1 metadata"
        }
    );
    assert_eq!(fs::read(&good).unwrap(), before);
    assert_eq!(fs::read(&bad).unwrap(), complex);
    assert!(!bad.with_extension("jxl").exists());
    s["jpegFallback"] = json!(true);
    s["effort"] = json!(4);
    let fallback_enabled = Settings::parse(s).unwrap();
    let next = root.join("fallback-enabled.json");
    let report = run_resolved(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        &[a.clone(), b.clone()],
        &fallback_enabled,
        next.clone(),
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
        report.results.items[0],
        Some(crate::batch_scheduler::JobResult::Success(_))
    ));
    let saved = QueueCheckpoint::new(next).read().unwrap().unwrap();
    assert_eq!(saved.results[&a]["status"], "success");
    assert_eq!(saved.states[&b], QueueState::Failed);
    assert_eq!(saved.results[&b]["message"], "JFIF layout or metadata needs review: Unsupported JPEG APP1 metadata");
    assert!(saved.results[&b]["outputPath"].is_null());
    assert_eq!(fs::read(&good).unwrap(), before);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn fallback_is_verified_named_checkpointed_and_does_not_change_originals() {
    use std::os::windows::fs::FileTimesExt;
    use crate::{
        batch_scheduler::JobResult, checkpointed_batch::Completed, mixed_batch::MixedReceipt,
    };
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let (magick, encoder, decoder, inspector) = (
        bin.join("imagemagick/magick.exe"),
        bin.join("cjxl.exe"),
        bin.join("djxl.exe"),
        bin.join("jxlinfo.exe"),
    );
    if [&magick, &encoder, &decoder, &inspector]
        .iter()
        .any(|p| !p.is_file())
    {
        return;
    }
    let root = std::env::var_os("JXL_TEST_FIXTURE_PARENT")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("mixed-fallback-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let cancel = AtomicBool::new(false);
    let timeout = Duration::from_secs(30);
    let small = root.join("small.jpg");
    let big = root.join("big.jpg");
    crate::process_runner::run_tool(
        &magick,
        &[
            "-size".into(),
            "64x64".into(),
            "xc:#804020".into(),
            "+noise".into(),
            "Random".into(),
            "-strip".into(),
            "-quality".into(),
            "1".into(),
            small.as_os_str().into(),
        ],
        &cancel,
        timeout,
    )
    .unwrap();
    crate::process_runner::run_tool(
        &magick,
        &[
            "-size".into(),
            "3000x2000".into(),
            "gradient:red-blue".into(),
            "-strip".into(),
            "-quality".into(),
            "95".into(),
            big.as_os_str().into(),
        ],
        &cancel,
        timeout,
    )
    .unwrap();
    let source_time = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(&small)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(source_time))
        .unwrap();
    let originals = [fs::read(&small).unwrap(), fs::read(&big).unwrap()];
    let a = uuid::Uuid::new_v4().to_string();
    let b = uuid::Uuid::new_v4().to_string();
    // Photoshop's APP13 resources must survive conversion byte for byte.
    let photoshop = root.join("photoshop.jpg");
    let mut original_photo = originals[1].clone();
    let resources = b"Photoshop 3.0\0";
    let mut app13 = vec![0xff, 0xed];
    app13.extend(((resources.len() + 2) as u16).to_be_bytes());
    app13.extend(resources);
    original_photo.splice(2..2, app13);
    fs::write(&photoshop, &original_photo).unwrap();
    if std::env::var_os("JXL_TEST_FIXTURE_PARENT").is_some() {
        // These newly created disposable inputs may still be receiving sync
        // metadata updates before the batch records their identities.
        std::thread::sleep(Duration::from_secs(5));
    }
    let c = uuid::Uuid::new_v4().to_string();
    let ids = vec![a.clone(), b.clone(), c.clone()];
    let paths: HashMap<_, _> = [
        (a.clone(), small.clone()),
        (b.clone(), big.clone()),
        (c.clone(), photoshop.clone()),
    ]
    .into();
    let sentinel = root.join("small [JPEG transcode e7].jxl");
    fs::write(&sentinel, b"sentinel").unwrap();
    let mut v = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    v["compareNearLossless"] = json!(false);
    v["compareJpegTranscode"] = json!(false);
    for (key, value) in [
        ("originalAction", json!("keep")),
        ("protectedOriginalAction", json!("keep")),
        ("keepOriginalIfNotSmaller", json!(true)),
        ("outputMode", json!("original")),
        ("existingAction", json!("rename-new")),
        ("appendNames", json!(true)),
        ("copyOutputCreationTime", json!(false)),
        ("copyOutputModifiedTime", json!(true)),
        ("distance", json!(5)),
        ("effort", json!(4)),
        ("mathMode", json!("vardct")),
        ("forceVardct", json!(true)),
        ("encoderThreads", json!(1)),
        ("encoderTimeoutMinutes", json!(1)),
        ("jpegFallback", json!(true)),
        ("assumeUntaggedSrgb", json!(true)),
    ] {
        v[key] = value;
    }
    let settings = Settings::parse(v).unwrap();
    let mut choices = crate::per_file_settings::Choices::default();
    choices.encoding.insert(
        a.clone(),
        Some(crate::per_file_settings::EncodingOverride {
            distance: Some(0.1),
            effort: Some(4),
            output_bit_depth: None,
        }),
    );
    choices.identities.insert(
        a.clone(),
        Some(SourceSnapshot::capture(&small, &cancel).unwrap().identity),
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
    let checkpoint = root.join("checkpoint.json");
    let external_journal = std::env::var_os("JXL_TEST_FIXTURE_PARENT")
        .map(|_| std::env::temp_dir().join(format!("mixed-fallback-journal-{}", uuid::Uuid::new_v4())));
    let journal = external_journal.clone().unwrap_or_else(|| root.join("journal"));
    let mut results = Vec::new();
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
        &journal,
        &root,
        &magick,
        &pt,
        &jt,
        &BatchControl::new(),
        &cancel,
        |event| {
            if let crate::checkpointed_batch::CheckpointNotice::Progress(crate::batch_scheduler::BatchEvent::Started { .. }) = event {
                fs::OpenOptions::new().write(true).open(&photoshop).unwrap()
                    .set_times(fs::FileTimes::new().set_created(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_400_000_000)))
                    .unwrap();
            }
            if let crate::checkpointed_batch::CheckpointNotice::Result { index, .. } = event {
                results.push(index)
            }
        },
    )
    .unwrap();
    let Some(JobResult::Success(Completed::Success(MixedReceipt::JpegFallback(Some(receipt))))) =
        &report.results.items[0]
    else {
        panic!("Expected fallback receipt")
    };
    let intent = crate::output_commit::review_intent(&receipt.intent_path).unwrap();
    assert_eq!(
        intent.intent.encoding_evidence,
        Some(crate::output_commit::EncodingEvidence::JpegTranscodeFallback)
    );
    assert_eq!(
        fs::metadata(&receipt.destination)
            .unwrap()
            .modified()
            .unwrap(),
        source_time
    );
    assert!(matches!(
        &report.results.items[1],
        Some(JobResult::Success(Completed::Success(
            MixedReceipt::LossyJfif(Some(_))
        )))
    ));
    results.sort();
    assert_eq!(results, vec![0, 1, 2]);
    let saved = QueueCheckpoint::new(checkpoint.clone())
        .read()
        .unwrap()
        .unwrap();
    assert_eq!(saved.results[&a]["encoding"], "jpeg-transcode");
    assert_eq!(saved.results[&a]["effort"], 7);
    assert_eq!(saved.results[&a]["requestedDistance"], 0.1);
    assert_eq!(saved.results[&a]["fallback"], true);
    assert!(saved.results[&a]["retainedTemporary"].is_null());
    assert!(saved.results[&a]["outputPath"]
        .as_str()
        .unwrap()
        .contains("[JPEG transcode e7] (1).jxl"));
    assert_eq!(
        saved.files[0]["plannedOutput"],
        saved.results[&a]["outputPath"]
    );
    assert_eq!(saved.files[0]["plannedEncoding"]["kind"], "jpeg-transcode");
    assert_eq!(saved.results[&b]["encoding"], "lossy-jfif");
    // The deliberately malformed Photoshop payload is rejected by the
    // encoder. A metadata-only filesystem change must not turn that into a
    // lossless fallback.
    assert_eq!(saved.results[&c]["status"], "error");
    assert!(saved.results[&c]["outputPath"].is_null());
    assert!(saved.results[&c]["encoding"].is_null());
    assert_eq!(fs::read(&photoshop).unwrap(), original_photo);
    assert_eq!(fs::read(&sentinel).unwrap(), b"sentinel");
    assert_eq!(fs::read(&small).unwrap(), originals[0]);
    assert_eq!(fs::read(&big).unwrap(), originals[1]);
    assert!(crate::queue_recovery::assess(&fs::read(checkpoint).unwrap(), &HashMap::new()).is_ok());
    assert!(!fs::read_dir(&root)
        .unwrap()
        .filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().ends_with(".tmp.jxl")));
    crate::retry::retry_locked(&cancel, || fs::remove_dir_all(&root)).unwrap();
    if let Some(journal) = external_journal { fs::remove_dir_all(journal).unwrap(); }
}

#[test]
fn skips_when_both_reencode_and_lossless_transcode_are_larger() {
    use crate::{batch_scheduler::JobResult, checkpointed_batch::Completed, mixed_batch::MixedReceipt};
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
    let magick = bin.join("imagemagick/magick.exe");
    let encoder = bin.join("cjxl.exe");
    let decoder = bin.join("djxl.exe");
    let inspector = bin.join("jxlinfo.exe");
    let root = std::env::temp_dir().join(format!("jxl-fallback-skip-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let source = root.join("source.jpg");
    let cancel = AtomicBool::new(false);
    crate::process_runner::run_tool(&magick, &["-seed".into(), "42".into(), "-size".into(), "32x32".into(), "plasma:fractal".into(), "-strip".into(), "-quality".into(), "5".into(), source.as_os_str().into()], &cancel, Duration::from_secs(30)).unwrap();
    let original = fs::read(&source).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let mut raw = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    raw["compareNearLossless"] = json!(false);
    raw["compareJpegTranscode"] = json!(false);
    for (key, value) in [("originalAction",json!("keep")), ("protectedOriginalAction",json!("keep")), ("outputMode",json!("original")), ("existingAction",json!("rename-new")), ("distance",json!(0.1)), ("effort",json!(4)), ("mathMode",json!("vardct")), ("forceVardct",json!(true)), ("encoderThreads",json!(1)), ("jpegFallback",json!(true)), ("assumeUntaggedSrgb",json!(true))] { raw[key] = value; }
    let settings = Settings::parse(raw).unwrap();
    let checkpoint = root.join("checkpoint.json");
    let tools = Tools { encoder:&encoder, decoder:&decoder, inspector:&inspector };
    let jpeg_tools = JpegTools { encoder:&encoder, decoder:&decoder };
    let report = run_resolved(|_| Ok(source.clone()), &[id.clone()], &settings, checkpoint.clone(), &root.join("journal"), &root, &magick, &tools, &jpeg_tools, &BatchControl::new(), &cancel, |_| {}).unwrap();
    assert!(matches!(&report.results.items[0], Some(JobResult::Success(Completed::Skipped(MixedReceipt::JpegFallback(None))))));
    let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
    assert_eq!(saved.states[&id], QueueState::Skipped);
    assert!(saved.results[&id]["message"].as_str().unwrap().contains("both larger"));
    assert_eq!(fs::read(&source).unwrap(), original);
    assert!(!fs::read_dir(&root).unwrap().filter_map(Result::ok).any(|entry| entry.path().extension().is_some_and(|ext| ext == "jxl")));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn lossless_jpeg_uses_pixel_then_reconstruction_then_skips_if_both_grow() {
    use crate::{batch_scheduler::JobResult, checkpointed_batch::Completed, mixed_batch::MixedReceipt};
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin");
    let (magick, encoder, decoder, inspector) = (bin.join("imagemagick/magick.exe"), bin.join("cjxl.exe"), bin.join("djxl.exe"), bin.join("jxlinfo.exe"));
    if [&magick, &encoder, &decoder, &inspector].iter().any(|p| !p.is_file()) { panic!("Required bundled JPEG XL test tools are missing"); }
    let root = std::env::temp_dir().join(format!("jxl-lossless-jpeg-fallback-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let cancel = AtomicBool::new(false);
    let timeout = Duration::from_secs(60);
    let specs = [("pixel.jpg", "512x512", "90", false), ("fallback.jpg", "64x64", "1", true), ("skip.jpg", "16x16", "10", true), ("progressive.jpg", "512x512", "90", false), ("metadata.jpg", "512x512", "90", false)];
    let mut ids = Vec::new();
    let mut paths = HashMap::new();
    let mut originals = Vec::new();
    for (name, size, quality, noise) in specs {
        let source = root.join(name);
        let mut args = vec!["-seed".into(), "42".into(), "-size".into(), size.into(), "xc:#804020".into()];
        if noise { args.extend(["+noise".into(), "Random".into()]); }
        if name == "progressive.jpg" { args.extend(["-interlace".into(), "Plane".into()]); }
        args.extend(["-strip".into(), "-quality".into(), quality.into(), source.as_os_str().into()]);
        crate::process_runner::run_tool(&magick, &args, &cancel, timeout).unwrap();
        if name == "metadata.jpg" {
            let mut bytes = fs::read(&source).unwrap();
            bytes.splice(2..2, [0xff, 0xfe, 0, 7, b'h', b'e', b'l', b'l', b'o']);
            fs::write(&source, bytes).unwrap();
        }
        originals.push(fs::read(&source).unwrap());
        let id = uuid::Uuid::new_v4().to_string();
        ids.push(id.clone()); paths.insert(id, source);
    }
    let mut raw = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    for (key, value) in [("originalAction",json!("keep")), ("protectedOriginalAction",json!("keep")), ("outputMode",json!("original")), ("existingAction",json!("rename-new")), ("appendNames",json!(true)), ("copyOutputCreationTime",json!(false)), ("copyOutputModifiedTime",json!(false)), ("preset",json!("lossless")), ("distance",json!(0)), ("effort",json!(7)), ("mathMode",json!("modular")), ("forceVardct",json!(true)), ("encoderThreads",json!(1)), ("jpegFallback",json!(true)), ("assumeUntaggedSrgb",json!(true))] { raw[key] = value; }
    let settings = Settings::parse(raw.clone()).unwrap();
    let pt = Tools { encoder: &encoder, decoder: &decoder, inspector: &inspector };
    let jt = JpegTools { encoder: &encoder, decoder: &decoder };
    let checkpoint = root.join("checkpoint.json");
    let report = run_resolved_observed(|id| paths.get(id).cloned().ok_or_else(|| io::Error::other("unknown")), &ids, &settings, &crate::per_file_settings::Choices::default(), checkpoint.clone(), &root.join("journal"), &root, &magick, &pt, &jt, &BatchControl::new(), &cancel, |_| {}).unwrap();
    assert!(matches!(&report.results.items[0], Some(JobResult::Success(Completed::Success(MixedReceipt::Raster(Some(_)))))), "{:?}", QueueCheckpoint::new(checkpoint.clone()).read().unwrap().unwrap().results);
    let Some(JobResult::Success(Completed::Success(MixedReceipt::JpegFallback(Some(receipt))))) = &report.results.items[1] else { panic!("Expected verified JPEG transcode fallback: {:?}", QueueCheckpoint::new(checkpoint.clone()).read().unwrap().unwrap().results); };
    assert!(crate::jpeg_reconstruction::verify(&receipt.destination, &decoder, &SourceSnapshot::capture(&paths[&ids[1]], &cancel).unwrap().identity, &cancel, timeout).unwrap());
    assert!(matches!(&report.results.items[2], Some(JobResult::Success(Completed::Skipped(MixedReceipt::JpegFallback(None))))));
    let Some(JobResult::Success(Completed::Success(MixedReceipt::JpegFallback(Some(progressive))))) = &report.results.items[3] else { panic!("Expected byte-exact fallback for progressive JPEG"); };
    assert!(crate::jpeg_reconstruction::verify(&progressive.destination, &decoder, &SourceSnapshot::capture(&paths[&ids[3]], &cancel).unwrap().identity, &cancel, timeout).unwrap());
    let Some(JobResult::Success(Completed::Success(MixedReceipt::JpegFallback(Some(metadata))))) = &report.results.items[4] else { panic!("Expected byte-exact fallback for JPEG metadata"); };
    assert!(crate::jpeg_reconstruction::verify(&metadata.destination, &decoder, &SourceSnapshot::capture(&paths[&ids[4]], &cancel).unwrap().identity, &cancel, timeout).unwrap());
    let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
    assert_eq!(saved.results[&ids[0]]["encoding"], "pixel-lossless");
    assert_eq!(saved.results[&ids[1]]["encoding"], "jpeg-transcode");
    assert_eq!(saved.results[&ids[2]]["status"], "skipped");
    assert!(saved.results[&ids[3]]["message"].as_str().unwrap().contains("verification is unavailable"));
    let existing = receipt.destination.clone();
    let existing_bytes = fs::read(&existing).unwrap();
    raw["existingAction"] = json!("skip");
    let skip_settings = Settings::parse(raw).unwrap();
    let second_checkpoint = root.join("collision-checkpoint.json");
    let collision = run_resolved_observed(|id| paths.get(id).cloned().ok_or_else(|| io::Error::other("unknown")), &ids[1..2], &skip_settings, &crate::per_file_settings::Choices::default(), second_checkpoint.clone(), &root.join("journal"), &root, &magick, &pt, &jt, &BatchControl::new(), &cancel, |_| {}).unwrap();
    assert!(matches!(&collision.results.items[0], Some(JobResult::Success(Completed::Skipped(MixedReceipt::Raster(None))))));
    assert_eq!(fs::read(&existing).unwrap(), existing_bytes);
    assert!(QueueCheckpoint::new(second_checkpoint).read().unwrap().unwrap().results[&ids[1]]["message"].as_str().unwrap().contains("already exists"));
    for (index, id) in ids.iter().enumerate() { assert_eq!(fs::read(&paths[id]).unwrap(), originals[index]); }
    assert!(!fs::read_dir(&root).unwrap().filter_map(Result::ok).any(|entry| entry.file_name().to_string_lossy().ends_with(".tmp.jxl")));
    fs::remove_dir_all(root).unwrap();
}
