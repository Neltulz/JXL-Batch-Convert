use super::*;
use crate::{original_move_transaction::LockWait, process_runner::run_tool};
use std::{fs, path::Path, time::Duration};

struct TestDir(PathBuf);

impl TestDir {
    fn create(base: &Path) -> Self {
        let path = base.join(format!("jxl-mixed-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        if let Err(error) =
            LockWait::default().retry(&AtomicBool::new(false), || fs::remove_dir_all(&self.0))
        {
            eprintln!("Could not clean up {:?}: {error}", self.0);
            assert!(thread::panicking());
        }
    }
}

#[test]
#[ignore = "set JXL_DROPBOX_TEST_ROOT to an existing Dropbox test directory"]
fn dropbox_mixed_batch_moves_only_successful_originals() {
    let base = PathBuf::from(std::env::var_os("JXL_DROPBOX_TEST_ROOT").unwrap());
    let TestDir(ref root) = TestDir::create(&base);
    let TestDir(ref state) = TestDir::create(&std::env::temp_dir());
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let magick = bin.join("imagemagick/magick.exe");
    let cancel = AtomicBool::new(false);
    let timeout = Duration::from_secs(20);
    let mut originals = Vec::new();
    for (n, color) in ["red", "blue"].iter().enumerate() {
        let jpg = root.join(format!("photo-{n}.jpg"));
        run_tool(
            &magick,
            &[
                "-size".into(),
                "32x24".into(),
                format!("gradient:{color}-white").into(),
                jpg.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        originals.push((jpg.clone(), fs::read(jpg).unwrap()));

        let png = root.join(format!("graphic-{n}.png"));
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 32, 24);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .add_text_chunk("Comment".into(), format!("Keep original {n}"))
            .unwrap();
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[100 + n as u8; 32 * 24 * 3])
            .unwrap();
        fs::write(&png, &bytes).unwrap();
        originals.push((png, bytes));
    }
    let broken = root.join("broken.png");
    let malformed = b"\x89PNG\r\n\x1a\ntruncated";
    fs::write(&broken, malformed).unwrap();
    let mut paths: Vec<_> = originals.iter().map(|(p, _)| p.clone()).collect();
    paths.insert(1, broken.clone());
    let catalog = Arc::new(DropState::default());
    let intake =
        crate::drop_intake::build_result(crate::catalog::discover(&paths, &[]), &catalog).unwrap();
    let intake = serde_json::to_value(intake).unwrap();
    let ids: Vec<_> = intake["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids.len(), paths.len(), "{intake}");
    let mut settings = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    for (key, value) in serde_json::json!({
        "protectOriginals":true, "originalAction":"move", "protectedOriginalAction":"move",
        "protectedOriginalDestination":"configured", "originalSubfolder":"Moved",
        "keepOriginalIfNotSmaller":false, "outputMode":"original", "appendNames":false,
        "distance":0, "effort":7, "mathMode":"modular", "forceVardct":false, "encoderThreads":1
    })
    .as_object()
    .unwrap()
    {
        settings[key] = value.clone();
    }
    let coordinator = Arc::new(BatchCoordinator::default());
    let (batch, events) = coordinator
        .start_automatic(
            BatchRequest {
                catalog,
                ids,
                settings: Settings::parse(settings).unwrap(),
                choices: Default::default(),
                checkpoint: state.join("queue.json"),
                journal: state.join("journal"),
                scratch_root: state.clone(),
                reference_decoder: magick,
                encoder: bin.join("cjxl.exe"),
                decoder: bin.join("djxl.exe"),
                inspector: bin.join("jxlinfo.exe"),
            },
            crate::thumbnail_commands::ThumbnailState::default(),
        )
        .unwrap();
    coordinator.drain(batch).unwrap();
    let events: Vec<_> = events.into_iter().collect();
    assert!(
        matches!(events.last().map(|e| &e.kind), Some(ProgressKind::Finished(s)) if s.succeeded == originals.len() && s.failed == 1 && !s.cancelled && s.error.is_none()),
        "{events:?}"
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(
                e.kind,
                ProgressKind::OriginalAction {
                    status: "moved",
                    ..
                }
            ))
            .count(),
        originals.len(),
        "{events:?}"
    );
    let moved = root.join("Moved");
    assert_eq!(fs::read_dir(&moved).unwrap().count(), originals.len());
    assert_eq!(fs::read(&broken).unwrap(), malformed);
    assert!(!broken.with_extension("jxl").try_exists().unwrap());
    for (source, bytes) in originals {
        assert!(!source.try_exists().unwrap());
        let name = source.file_name().unwrap();
        assert_eq!(fs::read(moved.join(name)).unwrap(), bytes);
        let decoded = state.join(name);
        run_tool(
            &bin.join("djxl.exe"),
            &[
                source.with_extension("jxl").into_os_string(),
                decoded.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        if source.extension().unwrap() == "jpg" {
            assert_eq!(fs::read(decoded).unwrap(), bytes);
        } else {
            let mut reader = png::Decoder::new(fs::File::open(decoded).unwrap())
                .read_info()
                .unwrap();
            let mut pixels = vec![0; reader.output_buffer_size()];
            let frame = reader.next_frame(&mut pixels).unwrap();
            assert_eq!((frame.width, frame.height), (32, 24));
        }
    }
}
