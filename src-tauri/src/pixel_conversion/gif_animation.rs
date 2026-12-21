//! Bounded GIF animation decoding and composited playback verification.
use super::*;
use gif::{ColorOutput, DecodeOptions, DisposalMethod, MemoryLimit};
use std::{io::{Cursor, Read}, num::NonZeroU64};

const MAX_SOURCE: u64 = 64 * 1024 * 1024;
const MAX_FRAMES: usize = 256;
const MAX_SAMPLES: usize = 128 * 1024 * 1024;
const MAX_APNG: usize = 64 * 1024 * 1024;

// Read the container's loop extension independently: some encoders place it
// after the first frame, where the decoder's header-only repeat field misses it.
fn loop_count(data: &[u8]) -> io::Result<u32> {
    let bad = || invalid("Invalid GIF animation container");
    if data.len() < 13 || !matches!(&data[..6], b"GIF87a" | b"GIF89a") { return Err(bad()); }
    let mut pos = 13usize;
    if data[10] & 0x80 != 0 { pos = pos.checked_add(3 * (1usize << ((data[10] & 7) + 1))).ok_or_else(bad)?; }
    let mut loops = None;
    loop {
        let block = *data.get(pos).ok_or_else(bad)?;
        pos += 1;
        match block {
            0x3b if pos == data.len() => return Ok(loops.unwrap_or(1)),
            0x21 => {
                let label = *data.get(pos).ok_or_else(bad)?;
                pos += 1;
                // Plain-text extensions can draw on the GIF canvas and are
                // not represented by the image-frame decoder.
                if label == 0x01 { return Err(invalid("GIF plain-text rendering is unsupported")); }
                let mut first = true;
                let mut application = false;
                loop {
                    let len = *data.get(pos).ok_or_else(bad)? as usize;
                    pos += 1;
                    if len == 0 { break; }
                    let end = pos.checked_add(len).filter(|end| *end <= data.len()).ok_or_else(bad)?;
                    let part = &data[pos..end];
                    if first && label == 0xff && part == b"ICCRGBG1012" {
                        return Err(invalid("GIF embedded color profiles are unsupported"));
                    }
                    if first && label == 0xff && matches!(part, b"NETSCAPE2.0" | b"ANIMEXTS1.0") {
                        application = true;
                    } else if application {
                        if len != 3 || part[0] != 1 || loops.is_some() { return Err(bad()); }
                        let repeat = u16::from_le_bytes([part[1], part[2]]);
                        loops = Some(if repeat == 0 { 0 } else { u32::from(repeat) + 1 });
                        application = false;
                    }
                    first = false;
                    pos = end;
                }
                if application { return Err(bad()); }
            }
            0x2c => {
                let desc = data.get(pos..pos + 9).ok_or_else(bad)?;
                let flags = desc[8];
                pos += 9;
                if flags & 0x80 != 0 { pos = pos.checked_add(3 * (1usize << ((flags & 7) + 1))).ok_or_else(bad)?; }
                pos = pos.checked_add(1).filter(|v| *v <= data.len()).ok_or_else(bad)?;
                loop {
                    let len = *data.get(pos).ok_or_else(bad)? as usize;
                    pos += 1;
                    if len == 0 { break; }
                    pos = pos.checked_add(len).filter(|v| *v <= data.len()).ok_or_else(bad)?;
                }
            }
            _ => return Err(bad()),
        }
    }
}

fn to_apng(source: &Path, cancel: &AtomicBool) -> io::Result<Vec<u8>> {
    let file = std::fs::File::open(source)?;
    if file.metadata()?.len() > MAX_SOURCE { return Err(invalid("GIF exceeds animation size limit")); }
    let mut data = Vec::new();
    file.take(MAX_SOURCE + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_SOURCE || data.last() != Some(&0x3b) {
        return Err(invalid("Invalid GIF animation"));
    }
    let plays = loop_count(&data)?;
    let mut options = DecodeOptions::new();
    options.set_color_output(ColorOutput::RGBA);
    options.set_memory_limit(MemoryLimit::Bytes(NonZeroU64::new(MAX_SAMPLES as u64).unwrap()));
    options.check_frame_consistency(true);
    // Some decoders omit the LZW end marker after a complete frame. The GIF
    // decoder still requires every frame's declared pixel buffer to be full.
    let mut decoder = options.read_info(Cursor::new(data)).map_err(|_| invalid("Invalid GIF animation"))?;
    let (width, height) = (u32::from(decoder.width()), u32::from(decoder.height()));
    let size = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4))
        .filter(|n| *n > 0 && *n <= MAX_SAMPLES).ok_or_else(|| invalid("GIF animation dimensions exceed limit"))?;
    let background = decoder.bg_color().and_then(|i| decoder.global_palette().and_then(|p| p.get(i * 3..i * 3 + 3)))
        .map(|p| [p[0], p[1], p[2], 255]);
    let mut canvas = vec![0u8; size];
    let mut frames: Vec<(u16, Vec<u8>)> = Vec::new();
    while let Some(frame) = decoder.read_next_frame().map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("Invalid GIF animation frame: {e}")))? {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) { return Err(io::Error::new(io::ErrorKind::Interrupted, "GIF decoding cancelled")); }
        if frames.len() >= MAX_FRAMES || size.checked_mul(frames.len() + 1).is_none_or(|n| n > MAX_SAMPLES)
            || frame.delay == 0 || frame.buffer.len() != frame.width as usize * frame.height as usize * 4 {
            return Err(invalid("GIF animation exceeds frame or timing limits"));
        }
        if frames.is_empty() && frame.transparent.is_none() {
            if background.is_none() && (frame.left != 0 || frame.top != 0 || u32::from(frame.width) != width || u32::from(frame.height) != height) {
                return Err(invalid("GIF background color is ambiguous"));
            }
            for pixel in canvas.chunks_exact_mut(4) { pixel.copy_from_slice(&background.unwrap_or([0, 0, 0, 0])); }
        }
        let previous = (frame.dispose == DisposalMethod::Previous).then(|| canvas.clone());
        for y in 0..frame.height as usize {
            for x in 0..frame.width as usize {
                let src = (y * frame.width as usize + x) * 4;
                let dst = ((y + frame.top as usize) * width as usize + x + frame.left as usize) * 4;
                if frame.buffer[src + 3] != 0 { canvas[dst..dst + 4].copy_from_slice(&frame.buffer[src..src + 4]); }
            }
        }
        frames.push((frame.delay, canvas.clone()));
        match frame.dispose {
            DisposalMethod::Any | DisposalMethod::Keep => (),
            DisposalMethod::Previous => canvas = previous.unwrap(),
            DisposalMethod::Background => {
                let clear = if frame.transparent.is_some() { [0, 0, 0, 0] } else { background.ok_or_else(|| invalid("GIF background color is ambiguous"))? };
                for y in 0..frame.height as usize {
                    for x in 0..frame.width as usize {
                        let dst = ((y + frame.top as usize) * width as usize + x + frame.left as usize) * 4;
                        canvas[dst..dst + 4].copy_from_slice(&clear);
                    }
                }
            }
        }
    }
    if frames.len() < 2 { return Err(invalid("GIF is not an animated image")); }
    let mut apng = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut apng, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder.set_animated(frames.len() as u32, plays).map_err(io::Error::other)?;
        encoder.set_blend_op(png::BlendOp::Source).map_err(io::Error::other)?;
        encoder.set_dispose_op(png::DisposeOp::None).map_err(io::Error::other)?;
        let mut writer = encoder.write_header().map_err(io::Error::other)?;
        for (delay, pixels) in frames {
            writer.set_frame_delay(delay, 100).map_err(io::Error::other)?;
            writer.write_image_data(&pixels).map_err(io::Error::other)?;
        }
        writer.finish().map_err(io::Error::other)?;
    }
    if apng.len() > MAX_APNG { return Err(invalid("GIF animation intermediate exceeds limit")); }
    Ok(apng)
}

pub(super) fn convert(source: &Path, directory: &Path, journal: &Path, tools: Tools<'_>,
    cancel: &AtomicBool, timeout: Duration, expected: &SourceIdentity, output_limit: Option<u64>,
    encoding: &PngEncoding) -> io::Result<GifConverted> {
    if encoding.encoder().output_bit_depth.resolve(8) != 8 || encoding.encoder().alpha_distance != 0.0 {
        return Err(invalid("Animated GIF requires 8-bit output and exact alpha"));
    }
    let deadline = Instant::now().checked_add(timeout).ok_or_else(|| invalid("Invalid timeout"))?;
    let remaining = || deadline.checked_duration_since(Instant::now()).filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "GIF animation conversion timed out"));
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if &snapshot.identity != expected { return Err(invalid("GIF source changed since acceptance")); }
    let pin = snapshot.pin_read_only(cancel)?;
    let reference = to_apng(source, cancel)?;
    let original = super::webp_animation::timeline(&reference)?;
    let stage = crate::batch_staging::create_jxl(directory, journal)?;
    let args = encoder_arguments(Path::new("-"), Path::new("-"), encoding.encoder(), encoding.threads(), false)
        .into_iter().map(Into::into).collect::<Vec<_>>();
    crate::stage_process::encode_from_png(tools.encoder, &args, &reference, &stage,
        output_limit.unwrap_or(40 * 1024 * 1024), cancel, remaining()?).map_err(io::Error::other)?;
    let verified = stage.capture_after_encoding(cancel)?;
    let decoded = crate::process_runner::run_png_verification_binary(tools.decoder,
        &[stage.path().as_os_str().into(), "-".into(), "--output_format=apng".into(), "--num_threads=1".into()],
        cancel, remaining()?, MAX_APNG).map_err(io::Error::other)?;
    super::webp_animation::compare(&original, &super::webp_animation::timeline(&decoded)?,
        encoding.encoder().distance == 0.0, encoding.encoder().keep_invisible)?;
    let report = run(tools.inspector, vec!["-v".into(), stage.path().as_os_str().into()], cancel, deadline)?;
    for required in ["Have animation: 1", "Orientation: 1 (Normal)", "Color space: RGB", "White point: D65", "Primaries: sRGB", "Transfer function: sRGB"] {
        if !report.lines().any(|line| line.trim() == required) { return Err(invalid("GIF animation output color or orientation verification failed")); }
    }
    verified.assert_unchanged(cancel)?;
    pin.assert_unchanged(cancel)?;
    Ok(GifConverted { _converted: ConvertedStage { stage, verified, source_path: source.to_owned(), source_snapshot: snapshot },
        lossy: encoding.encoder().distance != 0.0, animated: true })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<u8> {
        let mut data = Vec::new();
        {
            let mut encoder = gif::Encoder::new(&mut data, 2, 1, &[255, 0, 0, 0, 0, 255]).unwrap();
            encoder.set_repeat(gif::Repeat::Infinite).unwrap();
            for (pixels, delay) in [(vec![0, 1], 6), (vec![1, 0], 12)] {
                let frame = gif::Frame { width: 2, height: 1, delay, buffer: pixels.into(), ..Default::default() };
                encoder.write_frame(&frame).unwrap();
            }
        }
        data
    }

    #[test]
    fn detects_animation_and_rejects_truncation_and_cancellation() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("source.gif");
        let data = fixture();
        std::fs::write(&path, &data).unwrap();
        let cancel = AtomicBool::new(false);
        let apng = to_apng(&path, &cancel).unwrap();
        assert!(super::super::webp_animation::timeline(&apng).is_ok());
        assert_eq!(std::fs::read(&path).unwrap(), data);
        std::fs::write(&path, &data[..data.len() - 1]).unwrap();
        assert!(to_apng(&path, &cancel).is_err());
        std::fs::write(&path, &data).unwrap();
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(to_apng(&path, &cancel).is_err());
    }

    #[test]
    fn detects_loop_extensions_even_after_image_frames() {
        let original = fixture();
        let start = original.windows(11).position(|w| w == b"NETSCAPE2.0").unwrap() - 3;
        let block = original[start..start + 19].to_vec();
        assert_eq!(loop_count(&original).unwrap(), 0);
        let mut finite = original.clone();
        finite[start + 16] = 2;
        assert_eq!(loop_count(&finite).unwrap(), 3);
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("finite.gif");
        std::fs::write(&path, &finite).unwrap();
        let apng = to_apng(&path, &AtomicBool::new(false)).unwrap();
        let reader = png::Decoder::new(Cursor::new(apng)).read_info().unwrap();
        assert_eq!(reader.info().animation_control.unwrap().num_plays, 3);
        let mut late = original.clone();
        late.drain(start..start + 19);
        assert_eq!(loop_count(&late).unwrap(), 1);
        late.splice(late.len() - 1..late.len() - 1, block.clone());
        assert_eq!(loop_count(&late).unwrap(), 0);
        let mut duplicate = original;
        duplicate.splice(duplicate.len() - 1..duplicate.len() - 1, block);
        assert!(loop_count(&duplicate).is_err());
        let mut text = fixture();
        text.splice(19..19, [0x21, 0x01, 0]);
        assert!(loop_count(&text).is_err());
        let mut profile = fixture();
        profile.splice(19..19, [b"\x21\xff\x0bICCRGBG1012".as_slice(), &[0]].concat());
        assert!(loop_count(&profile).is_err());
    }

    #[test]
    fn composites_transparent_subframes_and_previous_disposal() {
        let mut data = Vec::new();
        {
            let mut encoder = gif::Encoder::new(&mut data, 2, 1, &[255, 0, 0, 0, 0, 255]).unwrap();
            let first = gif::Frame { width: 2, height: 1, delay: 6, buffer: vec![0, 0].into(), ..Default::default() };
            let second = gif::Frame { width: 2, height: 1, delay: 6, transparent: Some(0), dispose: DisposalMethod::Previous, buffer: vec![0, 1].into(), ..Default::default() };
            let third = gif::Frame { width: 2, height: 1, delay: 6, transparent: Some(0), buffer: vec![1, 0].into(), ..Default::default() };
            for frame in [&first, &second, &third] { encoder.write_frame(frame).unwrap(); }
        }
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("source.gif");
        std::fs::write(&path, &data).unwrap();
        let apng = to_apng(&path, &AtomicBool::new(false)).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(apng)).read_info().unwrap();
        let mut buffer = vec![0; reader.output_buffer_size()];
        for expected in [
            [255, 0, 0, 255, 255, 0, 0, 255],
            [255, 0, 0, 255, 0, 0, 255, 255],
            [0, 0, 255, 255, 255, 0, 0, 255],
        ] {
            let info = reader.next_frame(&mut buffer).unwrap();
            assert_eq!(&buffer[..info.buffer_size()], &expected);
        }
    }

    #[tokio::test]
    #[ignore = "requires explicitly selected GIF source"]
    async fn selected_gif_converts_and_retains_original() {
        let path = std::path::PathBuf::from(std::env::var_os("JXL_TEST_ANIMATED_GIF").unwrap());
        let root = tempfile::tempdir().unwrap();
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let cancel = AtomicBool::new(false);
        let snapshot = SourceSnapshot::capture(&path, &cancel).unwrap();
        let metadata = crate::gif_metadata::inspect(&path).unwrap();
        assert_eq!((metadata.width, metadata.height, metadata.frames), (498, 498, 45));
        let copy = root.path().join("source.gif");
        std::fs::copy(&path, &copy).unwrap();
        if let Some(output) = std::env::var_os("JXL_GIF_REFERENCE_OUTPUT") {
            std::fs::write(output, to_apng(&copy, &cancel).unwrap()).unwrap();
        }
        let identity = SourceSnapshot::capture(&copy, &cancel).unwrap().identity;
        let mut encoding = PngEncoding::default();
        for distance in [1.0, 0.0] {
            encoding.encoder.distance = distance;
            encoding.encoder.math_mode = if distance == 0.0 { "modular" } else { "vardct" }.into();
            let converted = super::super::convert_gif(&copy, root.path(), &root.path().join("journal"), root.path(),
                Tools { encoder: &project.join("bin/cjxl.exe"), decoder: &project.join("bin/djxl.exe"),
                    inspector: &project.join("bin/jxlinfo.exe") }, true, &cancel,
                Duration::from_secs(180), &identity, Some(40 * 1024 * 1024), &encoding).unwrap();
            assert!(converted.animated);
            let converted = converted.for_publication(&cancel).await.unwrap();
            let destination = root.path().join(format!("result-{distance}.jxl"));
            let receipt = crate::output_commit::commit_gif(converted, &copy, &destination, &cancel, None).unwrap();
            assert!(receipt.pending.is_none());
            assert!(destination.is_file());
            snapshot.assert_unchanged(&cancel).unwrap();
        }
    }
}
