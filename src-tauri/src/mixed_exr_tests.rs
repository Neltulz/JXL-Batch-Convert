use super::*;
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
};
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0, 0, 0, 12, 73,
    68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0, 0, 73,
    69, 78, 68, 174, 66, 96, 130,
];
#[test]
fn exr_and_png_share_queue_and_preserve_sources() {
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let (magick, helper, oiio, encoder, decoder, inspector) = (
        bin.join("imagemagick/magick.exe"),
        bin.join("exr-alpha.exe"),
        bin.join("oiiotool.exe"),
        bin.join("cjxl.exe"),
        bin.join("djxl.exe"),
        bin.join("jxlinfo.exe"),
    );
    if [&magick, &helper, &oiio, &encoder, &decoder, &inspector]
        .iter()
        .any(|p| !p.is_file())
    {
        return;
    }
    let root = std::env::temp_dir().join(format!("jxl-mixed-exr-{}", uuid::Uuid::new_v4()));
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
    let pa = SourceSnapshot::capture(&png, &cancel).unwrap().identity;
    let pb = SourceSnapshot::capture(&exr, &cancel).unwrap().identity;
    let ident = |p: &crate::source_identity::SourceIdentity| serde_json::to_value(p).unwrap();
    let mut settings = serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap();
    settings["originalAction"] = json!("keep");
    settings["protectedOriginalAction"] = json!("keep");
    settings["keepOriginalIfNotSmaller"] = json!(false);
    settings["outputMode"] = json!("original");
    settings["existingAction"] = json!("skip");
    settings["appendNames"] = json!(false);
    settings["copyOutputCreationTime"] = json!(false);
    settings["copyOutputModifiedTime"] = json!(false);
    settings["distance"] = json!(0);
    settings["effort"] = json!(4);
    settings["mathMode"] = json!("modular");
    settings["forceVardct"] = json!(false);
    settings["encoderThreads"] = json!(1);
    settings["encoderTimeoutMinutes"] = json!(1);
    settings["exrAssumeSrgb"] = json!(true);
    let checkpoint = QueueCheckpoint::new(root.join("checkpoint.json"));
    checkpoint
        .begin(crate::checkpoint::Checkpoint {
            version: 1,
            settings,
            files: vec![json!({"id":a,"path":png}), json!({"id":b,"path":exr})],
            states: [
                (a.clone(), QueueState::Pending),
                (b.clone(), QueueState::Pending),
            ]
            .into(),
            modified: BTreeMap::new(),
            results: BTreeMap::new(),
            identities: [(a.clone(), ident(&pa)), (b.clone(), ident(&pb))].into(),
        })
        .unwrap();
    let jobs = vec![
        MixedJob::Png(PngJob {
            id: a.clone(),
            source: png.clone(),
            destination: png.with_extension("jxl"),
            expected_identity: pa,
            journal_dir: root.join("journal"),
        }),
        MixedJob::Exr(crate::exr_batch::ExrJob {
            id: b.clone(),
            source: exr.clone(),
            destination: exr.with_extension("jxl"),
            expected_identity: pb,
            journal_dir: root.join("journal"),
            scratch_root: root.clone(),
            helper,
            magick,
        }),
    ];
    let authorized: HashMap<_, _> = [(a.clone(), png.clone()), (b.clone(), exr.clone())].into();
    let mut es = PngEncoding::default().encoder().clone();
    es.effort = 4;
    let encoding = PngEncoding::new(es, 1).unwrap().with_untagged_srgb(true);
    let no_choice = QueueCheckpoint::new(root.join("no-choice.json"));
    let mut without_choice = checkpoint.read().unwrap().unwrap();
    without_choice.settings["exrAssumeSrgb"] = json!(false);
    no_choice.begin(without_choice).unwrap();
    let review_report = run_resolved(
        |id| {
            authorized
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        jobs.clone(),
        2,
        &BatchControl::new(),
        &no_choice,
        &Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        },
        &JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        },
        &cancel,
        Duration::from_secs(60),
        ResourceReserves::default(),
        &encoding,
        |_| {},
    )
    .unwrap();
    assert!(matches!(
        review_report.results.items[1],
        Some(crate::batch_scheduler::JobResult::Failure(_))
    ));
    let review = no_choice.read().unwrap().unwrap();
    assert_eq!(review.states[&a], QueueState::Succeeded);
    assert_eq!(review.states[&b], QueueState::Failed);
    assert_eq!(review.results[&b]["status"], "needs-review");
    assert!(!exr.with_extension("jxl").exists());
    fs::remove_file(png.with_extension("jxl")).unwrap();
    let report = run_resolved(
        |id| {
            authorized
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::other("unknown"))
        },
        jobs,
        2,
        &BatchControl::new(),
        &checkpoint,
        &Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        },
        &JpegTools {
            encoder: &encoder,
            decoder: &decoder,
        },
        &cancel,
        Duration::from_secs(60),
        ResourceReserves::default(),
        &encoding,
        |_| {},
    )
    .unwrap();
    assert!(matches!(
        report.results.items[0],
        Some(crate::batch_scheduler::JobResult::Success(
            Completed::Success(MixedReceipt::Png(Some(_)))
        ))
    ));
    assert!(matches!(
        report.results.items[1],
        Some(crate::batch_scheduler::JobResult::Success(
            Completed::Success(MixedReceipt::Exr(Some(_)))
        ))
    ));
    let saved = checkpoint.read().unwrap().unwrap();
    assert_eq!(saved.states[&a], QueueState::Succeeded);
    assert_eq!(saved.states[&b], QueueState::Succeeded);
    assert_eq!(fs::read(&png).unwrap(), PNG);
    assert_eq!(fs::read(&exr).unwrap(), original);
    assert!(exr.with_extension("jxl").exists());
    fs::remove_dir_all(root).unwrap();
}
