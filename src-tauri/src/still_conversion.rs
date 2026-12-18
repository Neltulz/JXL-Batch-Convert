use super::*;
use crate::{
    resource_estimate::{JobResources, Reservation},
    still_batch::StillJob,
};
const MIB: u64 = 1024 * 1024;
fn resources(width: u32, height: u32) -> io::Result<JobResources> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > 64 * MIB {
        return Err(invalid(
            "Still image exceeds the 67 megapixel verification budget",
        ));
    }
    // Reserve 64 bytes per pixel for codec workspaces and concurrent encoded
    // and decoded buffers. Allow 16-bit RGBA plus PNG and JXL overhead.
    Ok(JobResources {
        memory_bytes: (64 * pixels).max(1024 * MIB),
        temporary_bytes: (20 * pixels + 2 * MIB).max(160 * MIB),
        output_bytes: (10 * pixels + MIB).max(80 * MIB),
    })
}

#[test]
fn still_raster_budget_tracks_pixels_and_rejects_excess_before_allocating() {
    let small = resources(1, 1).unwrap();
    let large = resources(10000, 5000).unwrap();
    assert_eq!(small.memory_bytes, 1024 * MIB);
    assert_eq!(large.memory_bytes, 3_200_000_000);
    assert!(large.output_bytes > 400_000_000);
    assert!(large.temporary_bytes >= 2 * large.output_bytes);
    assert!(resources(8192, 8192).is_ok());
    assert!(resources(8193, 8192).is_err());
    assert!(resources(u32::MAX, u32::MAX).is_err());
    assert!(resources(0, 1).is_err());
}

pub(crate) fn convert(
    job: &StillJob,
    tools: &Tools<'_>,
    encoding: &PngEncoding,
    cancel: &AtomicBool,
    timeout: Duration,
    reserve: impl FnOnce(JobResources) -> io::Result<Reservation>,
) -> io::Result<ConvertedStage> {
    let source = SourceSnapshot::capture(&job.source, cancel)?;
    if source.identity != job.expected_identity {
        return Err(invalid("Raster changed since batch acceptance"));
    }
    let source_pin = source.pin_read_only(cancel)?;
    let path = &job.source;
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let coder =
        crate::still_format::coder(&extension).ok_or_else(|| invalid("Unsupported raster"))?;
    let dimensions = crate::still_format::validate(path, &extension, cancel)?;
    let needed = resources(dimensions.0, dimensions.1)?;
    let _reservation = reserve(needed)?;
    let limits = crate::png_samples::Limits {
        samples: dimensions.0 as usize * dimensions.1 as usize * 8,
        encoded: needed.output_bytes as usize,
    };
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "Raster conversion timed out"))
    };
    let magick = tools
        .decoder
        .parent()
        .ok_or_else(|| invalid("Missing decoder directory"))?
        .join("imagemagick/magick.exe");
    let bytes = decode(
        &job.source,
        &magick,
        encoding,
        cancel,
        remaining,
        coder,
        dimensions,
        (needed.memory_bytes * 3 / 4) as usize,
    )?;
    source_pin.assert_unchanged(cancel)?;
    let mut scratch = crate::restricted_scratch::RestrictedScratch::create(&job.scratch_root)?;
    let path = scratch.path.join("intermediate.png");
    let snapshot = write_intermediate_png(&path, &bytes, cancel)?;
    let pin = snapshot.pin_read_only(cancel)?;
    if std::fs::read(&path)? != bytes {
        return Err(invalid("Raster intermediate changed"));
    }
    drop(bytes);
    scratch.register(&path, &snapshot.identity)?;
    scratch.seal()?;
    let mut result = convert_png_with_budget(
        &path,
        job.destination
            .parent()
            .ok_or_else(|| invalid("Missing output directory"))?,
        &job.journal_dir,
        Tools {
            encoder: tools.encoder,
            decoder: tools.decoder,
            inspector: tools.inspector,
        },
        cancel,
        remaining()?,
        Some(&snapshot.identity),
        encoding,
        Some(needed.output_bytes),
        limits,
    );
    drop(pin);
    drop(snapshot);
    let mut protected = vec![source.identity.clone()];
    if let Ok(stage) = &mut result {
        // Release the intermediate snapshot before exclusive scratch cleanup.
        stage.source_path = job.source.clone();
        stage.source_snapshot = source;
        protected.push(stage.verified.identity().clone());
    }
    scratch.cleanup(&protected)?;
    source_pin.assert_unchanged(cancel)?;
    result
}

fn decode(
    path: &Path,
    magick: &Path,
    encoding: &PngEncoding,
    cancel: &AtomicBool,
    remaining: impl Fn() -> io::Result<Duration>,
    coder: &str,
    dimensions: (u32, u32),
    memory_limit: usize,
) -> io::Result<Vec<u8>> {
    if !encoding.assumes_untagged_srgb()
        || encoding.threads() != 1
        || encoding.encoder().distance > 5.0
        || encoding.encoder().effort > 9
    {
        return Err(invalid(
            "Raster input requires assumed sRGB, one thread, distance 0Ã¢â‚¬â€œ5 and effort 1Ã¢â‚¬â€œ9",
        ));
    }
    // Pass a fresh read-only handle for each pass. User paths never enter
    // ImageMagick's scene selector, filename expansion or glob parser.
    let composite = matches!(coder, "PSD" | "PSB");
    let input = format!("{coder}:-{}", if composite { "[0]" } else { "" });
    let run = |args: &[OsString], limit| {
        let (bytes, stderr) = crate::process_runner::run_raster_binary_limited(
            magick,
            args,
            cancel,
            remaining()?,
            limit,
            memory_limit,
            Some(File::open(path)?),
        )
        .map_err(io::Error::other)?;
        if !stderr.trim().is_empty() {
            return Err(invalid(format!("Raster decoder warning: {stderr}")));
        }
        Ok(bytes)
    };
    let report = run(
        &[
            "identify".into(),
            "-quiet".into(),
            "-limit".into(),
            "thread".into(),
            "1".into(),
            "-limit".into(),
            "disk".into(),
            "0".into(),
            "-format".into(),
            "%w|%h|%z|%[colorspace]|%[profiles]|%[orientation]|%A|%m\n".into(),
            input.clone().into(),
        ],
        64000,
    )?;
    let report = std::str::from_utf8(&report).map_err(|_| invalid("Invalid raster inspection"))?;
    let frame = crate::raster_inspection::select_frame(coder, report).map_err(invalid)?;
    let fields: Vec<_> = report.trim().split('|').collect();
    if (frame.width, frame.height) != dimensions
        || fields.len() != 8
        || fields[7] != coder
        || !matches!(fields[5], "Undefined" | "TopLeft")
        || !matches!(frame.colorspace.as_str(), "sRGB" | "Gray")
        || !frame.profiles.is_empty()
    {
        return Err(invalid(
            "Unsupported raster profile, orientation or color space",
        ));
    }
    let alpha = match fields[6] {
        "Blend" => true,
        "Undefined" | "Off" => false,
        _ => return Err(invalid("Ambiguous alpha channel")),
    };
    let depth = if frame.depth <= 8 { 8 } else { 16 };
    if encoding.encoder().output_bit_depth.resolve(depth) != depth {
        return Err(invalid("Select Auto or matching raster bit depth"));
    }
    let count = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|n| n.checked_mul(if alpha { 4 } else { 3 }))
        .and_then(|n| n.checked_mul(depth as usize / 8))
        .filter(|&n| n <= crate::still_format::MAX_SAMPLE_BYTES)
        .ok_or_else(|| invalid("Raster exceeds decoded sample budget"))?;
    let pixels = run(
        &[
            "-regard-warnings".into(),
            "-limit".into(),
            "thread".into(),
            "1".into(),
            "-limit".into(),
            "disk".into(),
            "0".into(),
            input.into(),
            "-depth".into(),
            depth.to_string().into(),
            "-endian".into(),
            "MSB".into(),
            if alpha { "RGBA:-" } else { "RGB:-" }.into(),
        ],
        count,
    )?;
    if pixels.len() != count {
        return Err(invalid("Unexpected raster sample count"));
    }
    let mut bytes = Vec::new();
    let mut writer = png::Encoder::new(&mut bytes, frame.width, frame.height);
    writer.set_color(if alpha {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    });
    writer.set_depth(if depth == 8 {
        png::BitDepth::Eight
    } else {
        png::BitDepth::Sixteen
    });
    writer.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    use std::io::Write;
    let mut writer = writer.write_header().map_err(io::Error::other)?;
    let mut stream = writer
        .stream_writer_with_size(65536)
        .map_err(io::Error::other)?;
    for block in pixels.chunks(256 * 1024) {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Raster conversion cancelled",
            ));
        }
        remaining()?;
        stream.write_all(block)?;
    }
    stream.finish().map_err(io::Error::other)?;
    writer.finish().map_err(io::Error::other)?;
    Ok(bytes)
}
