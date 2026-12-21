use super::*;
use crate::{
    batch_coordinator::{BatchCoordinator, BatchRequest, ProgressKind},
    drop_intake::{build_result, DropState},
    settings::Settings,
    thumbnail_commands::ThumbnailState,
};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Arc,
};

// Close the command pipe on assertion failure so the provider can unregister
// before the PowerShell runner removes its executable.
struct Provider(Child);
impl Drop for Provider {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "run tests/cloud-files/run.ps1 with MSVC and the Windows SDK"]
fn online_png_converts_and_moves_once() {
    let pixels: Vec<u8> = (0..16 * 16 * 3).map(|i| (i * 31 + i / 7) as u8).collect();
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 16, 16);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .add_text_chunk("Comment".into(), "Keep original metadata".into())
            .unwrap();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
    }
    let mut provider = Provider(
        Command::new(std::env::var_os("JXL_SYNTHETIC_PROVIDER").unwrap())
            .arg("--batch")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let commands = provider.0.stdin.as_mut().unwrap();
    commands
        .write_all(&(png.len() as u32).to_le_bytes())
        .unwrap();
    commands.write_all(&png).unwrap();
    let mut responses = BufReader::new(provider.0.stdout.take().unwrap()).lines();
    let ready = responses.next().unwrap().unwrap();
    let id = uuid::Uuid::parse_str(ready.strip_prefix("ready=").unwrap()).unwrap();
    let root = std::env::temp_dir().join(format!("jxl-cf-{:X}", id.braced()));
    let source = root.join("generated.png");
    let catalog = Arc::new(DropState::default());
    let intake = build_result(
        crate::catalog::discover(std::slice::from_ref(&source), &[]),
        &catalog,
    )
    .unwrap();
    let intake = serde_json::to_value(intake).unwrap();
    let file_id = intake["files"][0]["id"].as_str().unwrap().to_owned();
    let tag = tag_info(&open_attributes(&source).unwrap()).unwrap();
    // Windows may mask the provider's reparse tag from the client.
    assert!(needs_data(tag.FileAttributes), "{:08x}", tag.FileAttributes);
    commands.write_all(b"d").unwrap();
    assert_eq!(responses.next().unwrap().unwrap(), "convert");

    let scratch = std::env::temp_dir().join(format!("jxl-batch-{id}"));
    fs::create_dir(&scratch).unwrap();
    let _cleanup = Scratch(scratch.clone());
    let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bin");
    let mut values = serde_json::to_value(Settings::defaults("", 4)).unwrap();
    for (key, value) in serde_json::json!({
        "originalAction":"move", "protectedOriginalAction":"move", "originalSubfolder":"Moved",
        "keepOriginalIfNotSmaller":false, "outputMode":"original", "appendNames":false,
        "distance":0, "effort":7, "mathMode":"modular", "forceVardct":false, "encoderThreads":1
    })
    .as_object()
    .unwrap()
    {
        values[key] = value.clone();
    }
    let coordinator = Arc::new(BatchCoordinator::default());
    let (batch, events) = coordinator
        .start_automatic(
            BatchRequest {
                catalog,
                ids: vec![file_id],
                settings: Settings::parse(values).unwrap(),
                choices: Default::default(),
                checkpoint: scratch.join("queue.json"),
                journal: scratch.join("journal"),
                scratch_root: scratch.clone(),
                reference_decoder: bin.join("imagemagick/magick.exe"),
                encoder: bin.join("cjxl.exe"),
                decoder: bin.join("djxl.exe"),
                inspector: bin.join("jxlinfo.exe"),
            },
            ThumbnailState::default(),
        )
        .unwrap();
    coordinator.drain(batch).unwrap();
    let events: Vec<_> = events.into_iter().collect();
    assert!(
        matches!(events.last().map(|e| &e.kind), Some(ProgressKind::Finished(s)) if s.succeeded == 1 && s.failed == 0 && !s.cancelled && s.error.is_none()),
        "{events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(
            &e.kind,
            ProgressKind::OriginalAction {
                index: 0,
                status: "moved",
                ..
            }
        )),
        "{events:?}"
    );
    assert!(!source.try_exists().unwrap());
    assert_eq!(fs::read(root.join("Moved/generated.png")).unwrap(), png);

    let decoded = scratch.join("decoded.png");
    crate::process_runner::run_tool(
        &bin.join("djxl.exe"),
        &[
            root.join("generated.jxl").into_os_string(),
            decoded.clone().into_os_string(),
        ],
        &AtomicBool::new(false),
        Duration::from_secs(20),
    )
    .unwrap();
    let mut reader = png::Decoder::new(File::open(decoded).unwrap())
        .read_info()
        .unwrap();
    let mut data = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut data).unwrap();
    assert_eq!(
        (frame.width, frame.height, frame.color_type, frame.bit_depth),
        (16, 16, png::ColorType::Rgb, png::BitDepth::Eight)
    );
    assert_eq!(&data[..frame.buffer_size()], pixels);
    commands.write_all(b"v").unwrap();
    for line in responses {
        println!("{}", line.unwrap());
    }
    assert!(provider.0.wait().unwrap().success());
    assert!(!root.try_exists().unwrap());
}
