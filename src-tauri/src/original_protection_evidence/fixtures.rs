//! Real mixed conversion and deferred action checks, on temporary files only.
use crate::{
    batch_coordinator::{BatchCoordinator, BatchRequest, ProgressKind},
    drop_intake::{build_result, DropState},
    settings::Settings,
};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

fn png(path: &Path, color: png::ColorType, depth: png::BitDepth, tagged: bool, data: &[u8]) {
    let mut e = png::Encoder::new(fs::File::create(path).unwrap(), 2, 1);
    e.set_color(color);
    e.set_depth(depth);
    if tagged {
        e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    }
    if color == png::ColorType::Indexed {
        e.set_palette(vec![12, 34, 56, 78, 90, 123]);
        e.set_trns(vec![128, 255]);
    }
    e.write_header().unwrap().write_image_data(data).unwrap();
}

fn fixtures(root: &Path, bin: &Path) -> Vec<(&'static str, bool, bool)> {
    use png::{BitDepth::*, ColorType::*};
    use tiff::{
        encoder::{colortype, TiffEncoder},
        tags::Tag,
    };
    png(
        &root.join("gray.png"),
        Grayscale,
        Sixteen,
        true,
        &[0, 17, 99, 255],
    );
    png(
        &root.join("rgba.png"),
        Rgba,
        Eight,
        true,
        &[10, 20, 30, 0, 50, 60, 70, 80],
    );
    png(&root.join("palette.png"), Indexed, One, true, &[0x40]);
    png(
        &root.join("untagged.png"),
        Rgb,
        Eight,
        false,
        &[1, 2, 3, 4, 5, 6],
    );
    let mut bmp = vec![0; 62];
    bmp[..2].copy_from_slice(b"BM");
    bmp[2] = 62;
    bmp[10] = 54;
    bmp[14] = 40;
    bmp[18] = 2;
    bmp[22] = 1;
    bmp[26] = 1;
    bmp[28] = 24;
    bmp[54..60].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
    fs::write(root.join("plain.bmp"), &bmp).unwrap();
    bmp[38..42].copy_from_slice(&3780u32.to_le_bytes());
    fs::write(root.join("density.bmp"), bmp).unwrap();
    let mut tga = vec![0u8; 18];
    tga[2] = 2;
    tga[12] = 2;
    tga[14] = 1;
    tga[16] = 24;
    tga[17] = 0x20;
    tga.extend_from_slice(&[3, 2, 1, 6, 5, 4]);
    fs::write(root.join("truecolor.tga"), tga).unwrap();
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&[2, 0, 1, 0, 0x80, 0, 0, 255, 0, 0, 0, 0, 255]);
    gif.extend_from_slice(&[0x2c, 0, 0, 0, 0, 2, 0, 1, 0, 0, 2]);
    let codes = weezl::encode::Encoder::new(weezl::BitOrder::Lsb, 2)
        .encode(&[0, 1])
        .unwrap();
    gif.push(codes.len() as u8);
    gif.extend(codes);
    gif.extend([0, 0x3b]);
    fs::write(root.join("still.gif"), gif).unwrap();
    crate::process_runner::run_tool(
        &bin.join("imagemagick/magick.exe"),
        &[
            "-size".into(),
            "8x5".into(),
            "xc:#ff000080".into(),
            "-define".into(),
            "webp:lossless=true".into(),
            root.join("half.webp").into_os_string(),
        ],
        &AtomicBool::new(false),
        Duration::from_secs(20),
    )
    .unwrap();
    for (name, profile, metadata) in [
        ("profile.tif", true, false),
        ("image.tiff", false, false),
        ("notes.tif", true, true),
    ] {
        let mut tiff = TiffEncoder::new(fs::File::create(root.join(name)).unwrap()).unwrap();
        let mut im = tiff.new_image::<colortype::RGB16>(2, 1).unwrap();
        if metadata {
            im.encoder()
                .write_tag(Tag::Software, "Keep this tag")
                .unwrap();
        }
        if profile {
            let icc = fs::read(bin.join("imagemagick/sRGB.icc")).unwrap();
            im.encoder()
                .write_tag(Tag::IccProfile, icc.as_slice())
                .unwrap();
        }
        im.write_data(&[12, 345, 678, 9012, 34567, 65535]).unwrap();
    }
    // Name, eligible by default, eligible with explicit untagged consent.
    vec![
        ("gray.png", true, true),
        ("rgba.png", true, true),
        ("palette.png", true, true),
        ("untagged.png", false, true),
        ("plain.bmp", false, true),
        ("density.bmp", false, false),
        ("truecolor.tga", false, true),
        ("still.gif", false, true),
        ("half.webp", false, true),
        ("profile.tif", true, true),
        ("image.tiff", false, true),
        ("notes.tif", false, false),
    ]
}

fn run(
    root: &Path,
    bin: &Path,
    paths: &[PathBuf],
    allow: bool,
) -> Vec<crate::batch_coordinator::Progress> {
    let catalog = Arc::new(DropState::default());
    let intake = build_result(crate::catalog::discover(paths, &[]), &catalog).unwrap();
    let files = serde_json::to_value(intake).unwrap();
    let ids = files["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap().to_owned())
        .collect();
    let mut settings = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    for (k, v) in [
        ("originalAction", json!("move")),
        ("protectedOriginalAction", json!("keep")),
        ("keepOriginalIfNotSmaller", json!(false)),
        ("outputMode", json!("original")),
        ("existingAction", json!("skip")),
        ("appendNames", json!(false)),
        ("copyOutputCreationTime", json!(false)),
        ("copyOutputModifiedTime", json!(false)),
        ("distance", json!(0)),
        ("mathMode", json!("modular")),
        ("forceVardct", json!(false)),
        ("encoderThreads", json!(1)),
        ("allowAssumedSrgbOriginalActions", json!(allow)),
    ] {
        settings[k] = v;
    }
    let coordinator = Arc::new(BatchCoordinator::default());
    let (id, events) = coordinator
        .start_automatic(
            BatchRequest {
                catalog,
                ids,
                settings: Settings::parse(settings).unwrap(),
                choices: Default::default(),
                checkpoint: root.join("queue.json"),
                journal: root.join("journal"),
                scratch_root: root.to_owned(),
                reference_decoder: bin.join("imagemagick/magick.exe"),
                encoder: bin.join("cjxl.exe"),
                decoder: bin.join("djxl.exe"),
                inspector: bin.join("jxlinfo.exe"),
            },
            crate::thumbnail_commands::ThumbnailState::default(),
        )
        .unwrap();
    coordinator.drain(id).unwrap();
    events.into_iter().collect()
}

#[test]
fn mixed_lossless_moves_only_independently_verified_images() {
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    for allow in [true, false] {
        let root = super::tests::root();
        let cases = fixtures(&root, &bin);
        let paths: Vec<_> = cases.iter().map(|(name, _, _)| root.join(name)).collect();
        let originals: Vec<_> = paths.iter().map(|p| fs::read(p).unwrap()).collect();
        let events = run(&root, &bin, &paths, allow);
        let mut mismatches = Vec::new();
        for ((name, tagged, opted), bytes) in cases.into_iter().zip(originals) {
            let expected = if allow { opted } else { tagged };
            let source = root.join(name);
            let moved = root.join("_JXLBC_Originals").join(name);
            if !source.with_extension("jxl").is_file()
                || source.exists() == expected
                || moved.exists() != expected
            {
                mismatches.push(name);
                continue;
            }
            assert_eq!(
                fs::read(if expected { moved } else { source }).unwrap(),
                bytes
            );
        }
        assert!(
            mismatches.is_empty(),
            "opt-in {allow}: {mismatches:?}; {events:?}"
        );
        assert!(matches!(
            events.last().unwrap().kind,
            ProgressKind::Finished(_)
        ));
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn verified_raster_binds_delete_and_recycle_to_unchanged_files() {
    use super::AutomaticReceipt;
    use crate::{
        mixed_batch::MixedReceipt,
        original_eligibility::{assess_automatic_recycle, assess_automatic_verified_delete},
        original_move::Action,
        output_commit::commit_tga,
        pixel_conversion::{convert_tga, PngEncoding, Tools},
        source_identity::SourceSnapshot,
    };
    let root = super::tests::root();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let decoder = bin.join("djxl.exe");
    let inspector = bin.join("jxlinfo.exe");
    let cancel = AtomicBool::new(false);
    let source = root.join("original.tga");
    let output = root.join("result.jxl");
    let mut bytes = vec![0u8; 18];
    bytes[2] = 2;
    bytes[12] = 2;
    bytes[14] = 1;
    bytes[16] = 24;
    bytes[17] = 0x20;
    bytes.extend_from_slice(&[3, 2, 1, 6, 5, 4]);
    fs::write(&source, &bytes).unwrap();
    let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
    let stage = convert_tga(
        &source,
        &root,
        &root.join("journal"),
        &root,
        Tools {
            encoder: &bin.join("cjxl.exe"),
            decoder: &decoder,
            inspector: &inspector,
        },
        true,
        &cancel,
        Duration::from_secs(30),
        &snapshot.identity,
        Some(16 * 1024 * 1024),
        &PngEncoding::default(),
    )
    .unwrap();
    let published = MixedReceipt::Tga(Some(
        commit_tga(stage, &source, &output, &cancel, None).unwrap(),
    ));
    let cancelled = AtomicBool::new(true);
    let published = AutomaticReceipt::raster(published, &decoder, &inspector, true, &cancelled)
        .err()
        .unwrap();
    let published = AutomaticReceipt::raster(published, &decoder, &inspector, false, &cancel)
        .err()
        .unwrap();
    let verified = super::tests::briefly_locked(&output, || {
        AutomaticReceipt::raster(published, &decoder, &inspector, true, &cancel)
    })
    .ok()
    .unwrap();
    let delete = || assess_automatic_verified_delete(&verified, &root, true, false, &cancel);
    assert_eq!(delete().unwrap().unwrap().action(), Action::Delete);
    assert_eq!(
        assess_automatic_recycle(&verified, false, &cancel)
            .unwrap()
            .unwrap()
            .action(),
        Action::Recycle
    );
    assert!(assess_automatic_recycle(&verified, true, &cancel)
        .unwrap()
        .is_none());
    assert!(assess_automatic_recycle(&verified, false, &cancelled).is_err());
    fs::write(&output, b"replacement").unwrap();
    assert!(delete().is_err());
    assert!(assess_automatic_recycle(&verified, false, &cancel).is_err());
    assert_eq!(fs::read(source).unwrap(), bytes);
    fs::remove_dir_all(root).unwrap();
}
