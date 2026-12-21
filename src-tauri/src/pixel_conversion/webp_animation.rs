//! Bounded animated WebP conversion with composited-timeline verification.
use super::*;
use std::io::Cursor;

const MAX_APNG: usize = 64 * 1024 * 1024;
const MAX_FRAME_BYTES: usize = 128 * 1024 * 1024;

struct Frame { millis: u64, rgba: Vec<u8> }
pub(super) struct Timeline { width: u32, height: u32, plays: u32, frames: Vec<Frame> }

pub(super) fn timeline(bytes: &[u8]) -> io::Result<Timeline> {
    if bytes.len() > MAX_APNG { return Err(invalid("Animation verification input exceeds limit")); }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_limits(png::Limits { bytes: MAX_FRAME_BYTES });
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|_| invalid("Invalid decoded animation"))?;
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    let control = info.animation_control.ok_or_else(|| invalid("Output is not animated"))?;
    let pixels = (width as usize).checked_mul(height as usize).and_then(|v| v.checked_mul(4))
        .filter(|v| *v > 0 && *v <= MAX_FRAME_BYTES).ok_or_else(|| invalid("Animation dimensions exceed limit"))?;
    if control.num_frames == 0 || control.num_frames > 256
        || pixels.checked_mul(control.num_frames as usize).filter(|v| *v <= MAX_FRAME_BYTES).is_none() {
        return Err(invalid("Animation exceeds verification budget"));
    }
    let mut canvas = vec![0u8; pixels];
    let mut output = vec![0u8; reader.output_buffer_size()];
    let mut frames = Vec::new();
    for _ in 0..control.num_frames {
        let frame_info = reader.next_frame(&mut output).map_err(|_| invalid("Invalid animation frame"))?;
        let frame = reader.info().frame_control.ok_or_else(|| invalid("Animation frame has no timing"))?;
        let channels = match frame_info.color_type { png::ColorType::Rgb => 3, png::ColorType::Rgba => 4, _ => return Err(invalid("Unsupported animation color")) };
        if frame_info.bit_depth != png::BitDepth::Eight || frame.width != frame_info.width || frame.height != frame_info.height
            || frame.x_offset.checked_add(frame.width).is_none_or(|v| v > width)
            || frame.y_offset.checked_add(frame.height).is_none_or(|v| v > height) {
            return Err(invalid("Invalid animation frame bounds"));
        }
        let denominator = if frame.delay_den == 0 { 100 } else { frame.delay_den as u64 };
        let numerator = u64::from(frame.delay_num) * 1000;
        if numerator == 0 || numerator % denominator != 0 { return Err(invalid("Unsupported animation frame timing")); }
        let before = (frame.dispose_op == png::DisposeOp::Previous).then(|| canvas.clone());
        for y in 0..frame.height as usize {
            for x in 0..frame.width as usize {
                let s = (y * frame.width as usize + x) * channels;
                let d = ((y + frame.y_offset as usize) * width as usize + x + frame.x_offset as usize) * 4;
                let alpha = if channels == 4 { output[s + 3] } else { 255 };
                if frame.blend_op == png::BlendOp::Source || alpha == 255 {
                    canvas[d..d + 3].copy_from_slice(&output[s..s + 3]); canvas[d + 3] = alpha;
                } else if alpha != 0 {
                    let a = u32::from(alpha); let old = u32::from(canvas[d + 3]);
                    let combined = a * 255 + old * (255 - a);
                    for c in 0..3 { canvas[d + c] = ((u32::from(output[s + c]) * a * 255 + u32::from(canvas[d + c]) * old * (255 - a) + combined / 2) / combined) as u8; }
                    canvas[d + 3] = ((combined + 127) / 255) as u8;
                }
            }
        }
        frames.push(Frame { millis: numerator / denominator, rgba: canvas.clone() });
        match frame.dispose_op {
            png::DisposeOp::None => (),
            png::DisposeOp::Previous => canvas = before.unwrap(),
            png::DisposeOp::Background => for y in frame.y_offset..frame.y_offset + frame.height {
                let start = ((y * width + frame.x_offset) * 4) as usize;
                canvas[start..start + frame.width as usize * 4].fill(0);
            },
        }
    }
    Ok(Timeline { width, height, plays: control.num_plays, frames })
}

pub(super) fn compare(a: &Timeline, b: &Timeline, lossless: bool, keep_invisible: bool) -> io::Result<()> {
    if (a.width, a.height, a.plays) != (b.width, b.height, b.plays) { return Err(invalid("Animation dimensions or loop count changed")); }
    let (mut i, mut j, mut ar, mut br) = (0, 0, 0, 0);
    while i < a.frames.len() && j < b.frames.len() {
        let af = &a.frames[i]; let bf = &b.frames[j];
        if ar == 0 { ar = af.millis; } if br == 0 { br = bf.millis; }
        let (mut error, mut samples) = (0u64, 0u64);
        for (x, y) in af.rgba.chunks_exact(4).zip(bf.rgba.chunks_exact(4)) {
            if x[3] != y[3] { return Err(invalid("Animation composited alpha differs")); }
            if keep_invisible && x[3] == 0 && x[..3] != y[..3] {
                return Err(invalid("Animation invisible pixel colors differ"));
            }
            if x[3] != 0 || keep_invisible {
                for c in 0..3 { error += u64::from(x[c].abs_diff(y[c])); samples += 1; }
            }
        }
        if (lossless && error != 0) || (!lossless && error > samples * 64) {
            return Err(invalid("Animation composited pixels differ"));
        }
        let step = ar.min(br); ar -= step; br -= step;
        if ar == 0 { i += 1; } if br == 0 { j += 1; }
    }
    if i != a.frames.len() || j != b.frames.len() { return Err(invalid("Animation duration differs")); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn f(color: u8, millis: u64) -> Frame { Frame { millis, rgba: vec![color, 0, 0, 255] } }
    fn t(frames: Vec<Frame>) -> Timeline { Timeline { width: 1, height: 1, plays: 0, frames } }
    #[test]
    fn compares_composited_timing_across_merged_identical_frames() {
        let source = t(vec![f(0, 33), f(0, 34), f(200, 33)]);
        assert!(compare(&source, &t(vec![f(0, 67), f(200, 33)]), true, true).is_ok());
        assert!(compare(&source, &t(vec![f(0, 66), f(200, 34)]), true, true).is_err());
        assert!(compare(&source, &t(vec![f(200, 67), f(0, 33)]), false, true).is_err());
        assert!(compare(&source, &t(vec![f(0, 66), f(200, 33)]), true, true).is_err());
        let mut wrong_loop = t(vec![f(0, 67), f(200, 33)]);
        wrong_loop.plays = 1;
        assert!(compare(&source, &wrong_loop, true, true).is_err());
        let mut wrong_alpha = t(vec![f(0, 67), f(200, 33)]);
        wrong_alpha.frames[1].rgba[3] = 254;
        assert!(compare(&source, &wrong_alpha, false, true).is_err());
    }

    #[test]
    fn keep_invisible_checks_fully_transparent_color() {
        let source = t(vec![Frame { millis: 10, rgba: vec![192, 0, 0, 0] }]);
        let changed = t(vec![Frame { millis: 10, rgba: vec![0, 0, 0, 0] }]);
        assert!(compare(&source, &changed, true, true).is_err());
        assert!(compare(&source, &changed, true, false).is_ok());
        assert!(compare(&source, &changed, false, true).is_err());
        let different = t(vec![Frame { millis: 10, rgba: vec![255, 255, 255, 0] }]);
        assert!(compare(&source, &different, false, true).is_err());
    }

    #[tokio::test]
    async fn converts_selected_real_animation_without_changing_source() {
        let Some(path) = std::env::var_os("JXL_TEST_ANIMATED_WEBP") else { return; };
        let actual_source = std::path::PathBuf::from(path);
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let helper = std::env::var_os("CARGO_TARGET_DIR").map(std::path::PathBuf::from)
            .unwrap_or_else(|| project.join("target")).join("debug/webp_reference.exe");
        let temp = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let original = SourceSnapshot::capture(&actual_source, &cancel).unwrap();
        let source = temp.path().join("source.webp");
        std::fs::copy(&actual_source, &source).unwrap();
        let source_snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let mut encoding = PngEncoding::default();
        for distance in [0.0, 1.0] {
            encoding.encoder.distance = distance;
            encoding.encoder.math_mode = if distance == 0.0 { "modular" } else { "vardct" }.into();
            let converted = super::super::convert_webp(&source, temp.path(), &temp.path().join("journal"), temp.path(),
                Tools { encoder: &project.join("bin/cjxl.exe"), decoder: &project.join("bin/djxl.exe"),
                    inspector: &project.join("bin/jxlinfo.exe") }, &helper, true, &cancel,
                Duration::from_secs(90), &source_snapshot.identity, Some(40 * 1024 * 1024), &encoding).unwrap();
            assert!(converted.animated);
            let converted = converted.for_publication(&cancel).await.unwrap();
            let dest = temp.path().join(format!("animation-{distance}.jxl"));
            let receipt = crate::output_commit::commit_webp(converted, &source, &dest, &cancel, None).unwrap();
            assert!(receipt.pending.is_none());
            assert!(dest.is_file());
            source_snapshot.assert_unchanged(&cancel).unwrap();
            original.assert_unchanged(&cancel).unwrap();
        }
    }
}

pub(super) fn convert(source: &Path, directory: &Path, journal: &Path, tools: Tools<'_>, helper: &Path,
    cancel: &AtomicBool, timeout: Duration, expected: &SourceIdentity, output_limit: Option<u64>,
    encoding: &PngEncoding) -> io::Result<WebpConverted> {
    if encoding.encoder().output_bit_depth.resolve(8) != 8 || encoding.encoder().alpha_distance != 0.0 {
        return Err(invalid("Animated WebP requires 8-bit output and exact alpha"));
    }
    let deadline = Instant::now().checked_add(timeout).ok_or_else(|| invalid("Invalid timeout"))?;
    let remaining = || deadline.checked_duration_since(Instant::now()).filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "Animation conversion timed out"));
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if &snapshot.identity != expected { return Err(invalid("WebP source changed since acceptance")); }
    let pin = snapshot.pin_read_only(cancel)?;
    let (reference, _) = crate::process_runner::run_raster_binary_limited(helper,
        &[source.as_os_str().into(), "--assume-srgb".into(), "--animation".into()], cancel,
        remaining()?, MAX_APNG, 512 * 1024 * 1024, None).map_err(io::Error::other)?;
    let original = timeline(&reference)?;
    let stage = crate::batch_staging::create_jxl(directory, journal)?;
    let args = encoder_arguments(Path::new("-"), Path::new("-"), encoding.encoder(), encoding.threads(), false)
        .into_iter().map(Into::into).collect::<Vec<_>>();
    crate::stage_process::encode_from_png(tools.encoder, &args, &reference, &stage,
        output_limit.unwrap_or(40 * 1024 * 1024), cancel, remaining()?).map_err(io::Error::other)?;
    let verified = stage.capture_after_encoding(cancel)?;
    let decoded = crate::process_runner::run_png_verification_binary(tools.decoder,
        &[stage.path().as_os_str().into(), "-".into(), "--output_format=apng".into(), "--num_threads=1".into()],
        cancel, remaining()?, MAX_APNG).map_err(io::Error::other)?;
    compare(&original, &timeline(&decoded)?, encoding.encoder().distance == 0.0, encoding.encoder().keep_invisible)?;
    let report = run(tools.inspector, vec!["-v".into(), stage.path().as_os_str().into()], cancel, deadline)?;
    for required in ["Have animation: 1", "Orientation: 1 (Normal)", "Color space: RGB", "White point: D65", "Primaries: sRGB", "Transfer function: sRGB"] {
        if !report.lines().any(|line| line.trim() == required) { return Err(invalid("Animation output color or orientation verification failed")); }
    }
    verified.assert_unchanged(cancel)?; pin.assert_unchanged(cancel)?;
    Ok(WebpConverted { _converted: ConvertedStage { stage, verified, source_path: source.to_owned(), source_snapshot: snapshot },
        lossy: encoding.encoder().distance != 0.0, animated: true })
}
