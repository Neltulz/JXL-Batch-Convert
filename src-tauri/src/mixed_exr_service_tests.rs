use super::*;
use std::{collections::HashMap, fs, time::Duration};
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0, 0, 0, 12, 73,
    68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0, 0, 73,
    69, 78, 68, 174, 66, 96, 130,
];

#[test]
fn mixed_rgba16_requires_reviewed_straight_alpha_and_preserves_sources() {
    use crate::per_file_settings::{Choices, Color, IffAlpha};
    let root = std::env::temp_dir().join(format!("jxl-mixed-iff16-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let (oiio, encoder, decoder, inspector, magick) = (
        bin.join("oiiotool.exe"),
        bin.join("cjxl.exe"),
        bin.join("djxl.exe"),
        bin.join("jxlinfo.exe"),
        bin.join("imagemagick/magick.exe"),
    );
    let png = root.join("normal.png");
    fs::write(&png, PNG).unwrap();
    let rgba = root.join("rgba.png");
    let iff = root.join("review.iff");
    let samples: Vec<u8> = [
        0x1234u16, 0x3456, 0x789a, 0xcdef, 0x0123, 0x4567, 0x89ab, 0xfedc, 0x1357, 0x2468, 0x369a,
        0xeeee, 0x2345, 0x1555, 0x1777, 0,
    ]
    .into_iter()
    .flat_map(u16::to_be_bytes)
    .collect();
    let mut writer = png::Encoder::new(fs::File::create(&rgba).unwrap(), 2, 2);
    writer.set_color(png::ColorType::Rgba);
    writer.set_depth(png::BitDepth::Sixteen);
    writer
        .write_header()
        .unwrap()
        .write_image_data(&samples)
        .unwrap();
    let cancel = AtomicBool::new(false);
    crate::process_runner::run_tool(
        &oiio,
        &[
            "--no-autopremult".into(),
            rgba.as_os_str().into(),
            "-d".into(),
            "uint16".into(),
            "--compression".into(),
            "none".into(),
            "-o".into(),
            iff.as_os_str().into(),
        ],
        &cancel,
        Duration::from_secs(30),
    )
    .unwrap();
    let original = fs::read(&iff).unwrap();
    assert_eq!(
        crate::iff_rgb_verify::decode_rgba16(&original)
            .unwrap()
            .rgba_be,
        samples
    );
    let a = uuid::Uuid::new_v4().to_string();
    let b = uuid::Uuid::new_v4().to_string();
    let ids = vec![a.clone(), b.clone()];
    let paths: HashMap<_, _> = [(a, png.clone()), (b.clone(), iff.clone())].into();
    let mut v = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    for (key, value) in [
        ("originalAction", json!("keep")),
        ("protectedOriginalAction", json!("keep")),
        ("keepOriginalIfNotSmaller", json!(false)),
        ("outputMode", json!("subfolder")),
        ("existingAction", json!("rename-new")),
        ("appendNames", json!(true)),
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
    let settings = Settings::parse(v).unwrap();
    let png_output = crate::mixed_output_plan::base(&png, &settings, None).unwrap();
    let iff_output = crate::mixed_output_plan::base_with_review(
        &iff,
        &settings,
        None,
        Some(&Color::LinearSrgb),
        Some(&IffAlpha::Straight),
        Path::new(""),
    )
    .unwrap();
    assert!(iff_output.to_string_lossy().contains("LsRGB"));
    assert!(iff_output.to_string_lossy().contains("alpha-straight"));
    assert!(iff_output.to_string_lossy().contains("out-16bit"));
    let pt = Tools {
        encoder: &encoder,
        decoder: &decoder,
        inspector: &inspector,
    };
    let jt = JpegTools {
        encoder: &encoder,
        decoder: &decoder,
    };
    let identity = SourceSnapshot::capture(&iff, &cancel).unwrap().identity;
    let mut choices = Choices::default();
    choices.colors.insert(b.clone(), Some(Color::LinearSrgb));
    choices.identities.insert(b.clone(), Some(identity));
    choices
        .iff_alpha
        .insert(b.clone(), Some(IffAlpha::Premultiplied));
    let run = |choices: &Choices, label: &str, inject_collision: bool| {
        run_resolved_observed(
            |id| {
                paths
                    .get(id)
                    .cloned()
                    .ok_or_else(|| io::Error::other("unknown"))
            },
            &ids,
            &settings,
            choices,
            root.join(format!("{label}.json")),
            &root.join("journal"),
            &root,
            &magick,
            &pt,
            &jt,
            &BatchControl::new(),
            &cancel,
            |notice| {
                if inject_collision
                    && matches!(
                        notice,
                        crate::checkpointed_batch::CheckpointNotice::Progress(
                            BatchEvent::Started { .. }
                        )
                    )
                {
                    fs::write(&iff_output, b"race sentinel").unwrap();
                }
            },
        )
        .unwrap()
    };
    let review = run(&choices, "review", false);
    assert!(matches!(
        review.results.items[1],
        Some(crate::batch_scheduler::JobResult::Failure(_))
    ));
    assert!(!iff_output.exists());
    fs::remove_file(&png_output).unwrap();
    choices
        .iff_alpha
        .insert(b.clone(), Some(IffAlpha::Straight));
    let collision = run(&choices, "collision", true);
    assert!(matches!(
        collision.results.items[1],
        Some(crate::batch_scheduler::JobResult::Failure(_))
    ));
    assert_eq!(fs::read(&iff_output).unwrap(), b"race sentinel");
    assert_eq!(fs::read(&iff).unwrap(), original);
    fs::remove_file(&iff_output).unwrap();
    fs::remove_file(&png_output).unwrap();
    let converted = run(&choices, "converted", false);
    assert!(matches!(
        converted.results.items[1],
        Some(crate::batch_scheduler::JobResult::Success(
            crate::checkpointed_batch::Completed::Success(
                crate::mixed_batch::MixedReceipt::IffRgba16(Some(_))
            )
        ))
    ));
    assert_eq!(fs::read(&iff).unwrap(), original);
    assert!(iff_output.exists());
    fs::remove_file(&iff_output).unwrap();
    fs::remove_file(&png_output).unwrap();
    let mut changed = original.clone();
    changed.extend_from_slice(b"changed after review");
    fs::write(&iff, &changed).unwrap();
    let stale = run(&choices, "stale", false);
    assert!(matches!(
        stale.results.items[1],
        Some(crate::batch_scheduler::JobResult::Failure(_))
    ));
    assert!(!iff_output.exists());
    assert_eq!(fs::read(&iff).unwrap(), changed);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn service_requires_explicit_exr_color_and_runs_mixed_job() {
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let (magick, oiio, helper, encoder, decoder, inspector) = (
        bin.join("imagemagick/magick.exe"),
        bin.join("oiiotool.exe"),
        bin.join("exr-alpha.exe"),
        bin.join("cjxl.exe"),
        bin.join("djxl.exe"),
        bin.join("jxlinfo.exe"),
    );
    if [&magick, &oiio, &helper, &encoder, &decoder, &inspector]
        .iter()
        .any(|p| !p.is_file())
    {
        return;
    }
    let root = std::env::temp_dir().join(format!("jxl-exr-service-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let png = root.join("a.png");
    let exr = root.join("b.exr");
    fs::write(&png, PNG).unwrap();
    let cancel = AtomicBool::new(false);
    crate::process_runner::run_tool(
        &oiio,
        &[
            "--create".into(),
            "2x2".into(),
            "3".into(),
            "--fill:color=0.125,0.5,0.75".into(),
            "2x2".into(),
            "-d".into(),
            "half".into(),
            "-o".into(),
            exr.as_os_str().into(),
        ],
        &cancel,
        Duration::from_secs(30),
    )
    .unwrap();
    let original = fs::read(&exr).unwrap();
    let a = uuid::Uuid::new_v4().to_string();
    let b = uuid::Uuid::new_v4().to_string();
    let ids = vec![a.clone(), b.clone()];
    let paths: HashMap<_, _> = [(a, png.clone()), (b, exr.clone())].into();
    let mut v = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    v["originalAction"] = json!("keep");
    v["protectedOriginalAction"] = json!("keep");
    v["keepOriginalIfNotSmaller"] = json!(false);
    v["outputMode"] = json!("original");
    v["existingAction"] = json!("skip");
    v["appendNames"] = json!(false);
    v["copyOutputCreationTime"] = json!(false);
    v["copyOutputModifiedTime"] = json!(false);
    v["distance"] = json!(0);
    v["effort"] = json!(4);
    v["mathMode"] = json!("modular");
    v["forceVardct"] = json!(false);
    v["encoderThreads"] = json!(1);
    v["encoderTimeoutMinutes"] = json!(1);
    v["exrAssumeSrgb"] = json!(false);
    let missing = Settings::parse(v.clone()).unwrap();
    let checkpoint = root.join("checkpoint.json");
    let resolve = |id: &str| {
        paths
            .get(id)
            .cloned()
            .ok_or_else(|| io::Error::other("unknown id"))
    };
    let pt = Tools {
        encoder: &encoder,
        decoder: &decoder,
        inspector: &inspector,
    };
    let jt = JpegTools {
        encoder: &encoder,
        decoder: &decoder,
    };
    let review_report = run_resolved(
        resolve,
        &ids,
        &missing,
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
    assert!(matches!(
        review_report.results.items[1],
        Some(crate::batch_scheduler::JobResult::Failure(_))
    ));
    let review = QueueCheckpoint::new(checkpoint.clone())
        .read()
        .unwrap()
        .unwrap();
    assert_eq!(review.states[&ids[0]], QueueState::Succeeded);
    assert_eq!(review.states[&ids[1]], QueueState::Failed);
    assert_eq!(review.results[&ids[1]]["status"], "needs-review");
    assert!(!exr.with_extension("jxl").exists());
    fs::remove_file(png.with_extension("jxl")).unwrap();
    v["exrAssumeSrgb"] = json!(true);
    let settings = Settings::parse(v).unwrap();
    let mut per_file = crate::per_file_settings::Choices::default();
    per_file.colors.insert(
        ids[1].clone(),
        Some(crate::per_file_settings::Color::LinearSrgb),
    );
    per_file.encoding.insert(
        ids[1].clone(),
        Some(crate::per_file_settings::EncodingOverride {
            distance: Some(0.0),
            effort: Some(4),
            output_bit_depth: Some(json!("auto")),
        }),
    );
    per_file.identities.insert(
        ids[1].clone(),
        Some(
            crate::source_identity::SourceSnapshot::capture(&exr, &cancel)
                .unwrap()
                .identity,
        ),
    );
    let mut different_global = serde_json::to_value(&missing).unwrap();
    different_global["effort"] = json!(5);
    different_global["outputMode"] = json!("subfolder");
    different_global["existingAction"] = json!("rename-new");
    different_global["appendNames"] = json!(true);
    let different_global = Settings::parse(different_global).unwrap();
    let exr_base = crate::mixed_output_plan::base_with_review(
        &exr,
        &different_global,
        per_file.encoding[&ids[1]].as_ref(),
        per_file.colors[&ids[1]].as_ref(),
        None,
        Path::new(""),
    )
    .unwrap();
    fs::create_dir(exr_base.parent().unwrap()).unwrap();
    fs::write(&exr_base, b"sentinel").unwrap();
    let report = run_resolved_observed(
        resolve,
        &ids,
        &different_global,
        &per_file,
        root.join("configured-checkpoint.json"),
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
        report.results.items[1],
        Some(crate::batch_scheduler::JobResult::Success(
            crate::checkpointed_batch::Completed::Success(crate::mixed_batch::MixedReceipt::Exr(
                Some(_)
            ))
        ))
    ));
    assert_eq!(fs::read(&exr).unwrap(), original);
    assert_eq!(fs::read(&png).unwrap(), PNG);
    let saved = QueueCheckpoint::new(root.join("configured-checkpoint.json"))
        .read()
        .unwrap()
        .unwrap();
    let output = PathBuf::from(saved.results[&ids[1]]["outputPath"].as_str().unwrap());
    assert!(output.is_file());
    assert!(output.to_string_lossy().contains("LsRGB"));
    assert!(output.to_string_lossy().contains("(1).jxl"));
    assert_eq!(fs::read(&exr_base).unwrap(), b"sentinel");
    // A reviewed EXR can override a lossy global encoding independently of the PNG.
    let mut lossy_settings = serde_json::to_value(&settings).unwrap();
    lossy_settings["distance"] = json!(1.0);
    lossy_settings["effort"] = json!(4);
    lossy_settings["mathMode"] = json!("vardct");
    lossy_settings["forceVardct"] = json!(true);
    let lossy_settings = Settings::parse(lossy_settings).unwrap();
    per_file.encoding.insert(
        ids[1].clone(),
        Some(crate::per_file_settings::EncodingOverride {
            distance: Some(1.5),
            effort: Some(5),
            output_bit_depth: Some(json!("auto")),
        }),
    );
    let lossy_checkpoint = root.join("lossy-checkpoint.json");
    let report = run_resolved_observed(
        resolve,
        &ids,
        &lossy_settings,
        &per_file,
        lossy_checkpoint.clone(),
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
        report.results.items[1],
        Some(crate::batch_scheduler::JobResult::Success(
            crate::checkpointed_batch::Completed::Success(
                crate::mixed_batch::MixedReceipt::LossyExr(Some(_))
            )
        ))
    ));
    let lossy_saved = QueueCheckpoint::new(lossy_checkpoint)
        .read()
        .unwrap()
        .unwrap();
    assert_eq!(lossy_saved.results[&ids[1]]["distance"], json!(1.5));
    assert_eq!(lossy_saved.results[&ids[1]]["effort"], json!(5));
    assert_eq!(fs::read(&exr).unwrap(), original);
    assert_eq!(fs::read(&png).unwrap(), PNG);
    let alpha = root.join("alpha.exr");
    let another = root.join("another.png");
    fs::write(&another, PNG).unwrap();
    crate::process_runner::run_tool(
        &oiio,
        &[
            "--create".into(),
            "2x2".into(),
            "4".into(),
            "--fill:color=0.125,0.5,0.75,0.5".into(),
            "2x2".into(),
            "-d".into(),
            "half".into(),
            "-o".into(),
            alpha.as_os_str().into(),
        ],
        &cancel,
        Duration::from_secs(30),
    )
    .unwrap();
    let alpha_bytes = fs::read(&alpha).unwrap();
    let c = uuid::Uuid::new_v4().to_string();
    let d = uuid::Uuid::new_v4().to_string();
    let paths: HashMap<_, _> = [(c.clone(), another.clone()), (d.clone(), alpha.clone())].into();
    let alpha_checkpoint = root.join("alpha-checkpoint.json");
    let result = run_resolved(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        &[c.clone(), d.clone()],
        &settings,
        alpha_checkpoint.clone(),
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
        result.results.items[1],
        Some(crate::batch_scheduler::JobResult::Failure(_))
    ));
    let saved = QueueCheckpoint::new(alpha_checkpoint)
        .read()
        .unwrap()
        .unwrap();
    assert_eq!(saved.states[&c], QueueState::Succeeded);
    assert_eq!(saved.results[&d]["status"], "needs-review");
    assert_eq!(fs::read(&alpha).unwrap(), alpha_bytes);
    assert!(!alpha.with_extension("jxl").exists());
    let iff = root.join("sample.iff");
    let third = root.join("third.png");
    fs::write(&third, PNG).unwrap();
    crate::process_runner::run_tool(
        &oiio,
        &[
            "--create".into(),
            "2x2".into(),
            "4".into(),
            "--fill:color=0.1,0.3,0.7,0.5".into(),
            "2x2+0+0".into(),
            "-d".into(),
            "uint16".into(),
            "-o".into(),
            iff.as_os_str().into(),
        ],
        &cancel,
        Duration::from_secs(30),
    )
    .unwrap();
    let iff_bytes = fs::read(&iff).unwrap();
    let e = uuid::Uuid::new_v4().to_string();
    let f = uuid::Uuid::new_v4().to_string();
    let paths: HashMap<_, _> = [(e.clone(), third.clone()), (f.clone(), iff.clone())].into();
    let iff_checkpoint = root.join("iff-checkpoint.json");
    let unknown_checkpoint = root.join("iff-unknown-checkpoint.json");
    let mut iff_value = serde_json::to_value(&settings).unwrap();
    iff_value["iffColor"] = json!("unknown");
    let unknown_settings = Settings::parse(iff_value.clone()).unwrap();
    run_resolved(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        &[e.clone(), f.clone()],
        &unknown_settings,
        unknown_checkpoint.clone(),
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
    let unknown = QueueCheckpoint::new(unknown_checkpoint)
        .read()
        .unwrap()
        .unwrap();
    assert_eq!(unknown.states[&e], QueueState::Succeeded);
    assert_eq!(unknown.results[&f]["status"], "needs-review");
    assert!(unknown.results[&f]["message"]
        .as_str()
        .unwrap()
        .contains("color interpretation"));
    fs::remove_file(third.with_extension("jxl")).unwrap();
    iff_value["iffColor"] = json!("srgb");
    let iff_settings = Settings::parse(iff_value).unwrap();
    let result = run_resolved(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        &[e.clone(), f.clone()],
        &iff_settings,
        iff_checkpoint.clone(),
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
        result.results.items[1],
        Some(crate::batch_scheduler::JobResult::Failure(_))
    ));
    let saved = QueueCheckpoint::new(iff_checkpoint)
        .read()
        .unwrap()
        .unwrap();
    assert_eq!(saved.states[&e], QueueState::Succeeded);
    assert_eq!(saved.states[&f], QueueState::Failed);
    assert_eq!(saved.results[&f]["status"], "error");
    assert_eq!(saved.results[&f]["message"], "IFF layout needs review");
    assert_eq!(fs::read(&iff).unwrap(), iff_bytes);
    assert!(!iff.with_extension("jxl").exists());
    let narrow = root.join("narrow.iff");
    let ppm = root.join("narrow.ppm");
    let fourth = root.join("fourth.png");
    let mut ppm_bytes = b"P6\n2 2\n255\n".to_vec();
    ppm_bytes.extend([255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
    fs::write(&ppm, ppm_bytes).unwrap();
    fs::write(&fourth, PNG).unwrap();
    crate::process_runner::run_tool(
        &oiio,
        &[
            ppm.as_os_str().into(),
            "-d".into(),
            "uint8".into(),
            "--compression".into(),
            "none".into(),
            "-o".into(),
            narrow.as_os_str().into(),
        ],
        &cancel,
        Duration::from_secs(30),
    )
    .unwrap();
    let narrow_original = fs::read(&narrow).unwrap();
    let g = uuid::Uuid::new_v4().to_string();
    let h = uuid::Uuid::new_v4().to_string();
    let unsupported = root.join("unsupported.iff");
    fs::copy(&narrow, &unsupported).unwrap();
    let i = uuid::Uuid::new_v4().to_string();
    let paths: HashMap<_, _> = [
        (g.clone(), fourth.clone()),
        (h.clone(), narrow.clone()),
        (i.clone(), unsupported.clone()),
    ]
    .into();
    let checkpoint = root.join("iff-narrow-checkpoint.json");
    let mut selected = crate::per_file_settings::Choices::default();
    selected
        .colors
        .insert(h.clone(), Some(crate::per_file_settings::Color::Srgb));
    selected.identities.insert(
        h.clone(),
        Some(
            crate::source_identity::SourceSnapshot::capture(&narrow, &cancel)
                .unwrap()
                .identity,
        ),
    );
    selected.encoding.insert(
        h.clone(),
        Some(crate::per_file_settings::EncodingOverride {
            distance: Some(0.0),
            effort: Some(4),
            output_bit_depth: Some(json!("auto")),
        }),
    );
    selected
        .colors
        .insert(i.clone(), Some(crate::per_file_settings::Color::Srgb));
    selected.identities.insert(
        i.clone(),
        Some(
            crate::source_identity::SourceSnapshot::capture(&unsupported, &cancel)
                .unwrap()
                .identity,
        ),
    );
    selected.encoding.insert(
        i.clone(),
        Some(crate::per_file_settings::EncodingOverride {
            distance: Some(1.0),
            effort: Some(4),
            output_bit_depth: Some(json!("auto")),
        }),
    );
    let mut unknown_value = serde_json::to_value(&iff_settings).unwrap();
    unknown_value["effort"] = json!(5);
    unknown_value["iffColor"] = json!("unknown");
    let unknown_settings = Settings::parse(unknown_value).unwrap();
    let result = run_resolved_observed(
        |id| {
            paths
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        &[g.clone(), h.clone(), i.clone()],
        &unknown_settings,
        &selected,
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
    assert!(matches!(
        result.results.items[1],
        Some(crate::batch_scheduler::JobResult::Success(
            crate::checkpointed_batch::Completed::Success(crate::mixed_batch::MixedReceipt::Iff(
                Some(_)
            ))
        ))
    ));
    let saved = QueueCheckpoint::new(checkpoint).read().unwrap().unwrap();
    assert_eq!(saved.states[&g], QueueState::Succeeded);
    assert_eq!(saved.states[&h], QueueState::Succeeded);
    assert_eq!(saved.results[&i]["status"], "error");
    assert!(!unsupported.with_extension("jxl").exists());
    assert_eq!(fs::read(&unsupported).unwrap(), narrow_original);
    assert_eq!(
        saved.files.iter().find(|f| f["id"] == h).unwrap()["reviewedChoices"]["encoding"]["effort"],
        4
    );
    assert_eq!(
        saved.files.iter().find(|f| f["id"] == h).unwrap()["reviewedChoices"]["color"],
        "srgb"
    );
    assert_eq!(fs::read(&narrow).unwrap(), narrow_original);
    assert!(narrow.with_extension("jxl").is_file());
    fs::remove_dir_all(root).unwrap();
}
