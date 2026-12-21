//! Bounded independent PNG sample decoding and lossless/alpha comparison.
use std::{
    fs::File,
    io::{self, Cursor, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub encoded: usize,
    pub samples: usize,
}
pub(crate) const STANDARD: Limits = Limits { encoded: 160 * 1024 * 1024, samples: 128 * 1024 * 1024 };

impl Limits {
    /// Batch admission reserves 64 bytes per pixel. Allow up to two independently
    /// decoded 16-bit RGBA images plus compressed data within that reservation.
    pub(crate) fn for_batch(width: u64, height: u64) -> io::Result<Self> {
        let samples = width.checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(8))
            .and_then(|bytes| usize::try_from(bytes).ok())
            .filter(|bytes| (1..=crate::still_format::MAX_SAMPLE_BYTES).contains(bytes))
            .ok_or_else(|| invalid("Still image exceeds the 67 megapixel verification budget"))?;
        Ok(Self {
            samples,
            encoded: STANDARD.encoded.max(samples + samples / 8 + 1024 * 1024),
        })
    }

    pub(crate) fn decoder_limit(self, info: &crate::verification::SourceInfo) -> io::Result<usize> {
        let channels = if info.colorspace == "sRGB-gray" { 1 } else { 3 }
            + usize::from(info.has_alpha);
        let samples = (info.width as usize)
            .checked_mul(info.height as usize)
            .and_then(|v| v.checked_mul(channels))
            .and_then(|v| v.checked_mul((info.depth / 8) as usize))
            .filter(|v| *v > 0 && *v <= self.samples)
            .ok_or_else(|| invalid("PNG samples exceed verification size limit"))?;
        samples.checked_add(samples / 8)
            .and_then(|v| v.checked_add(1024 * 1024))
            .map(|v| v.min(self.encoded))
            .ok_or_else(|| invalid("PNG verification limit overflow"))
    }
}
const MAX_SAMPLES: usize = 64 * 1024 * 1024;
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
struct Samples {
    width: u32,
    height: u32,
    depth: png::BitDepth,
    color: png::ColorType,
    bytes: Vec<u8>,
}
// The png crate expands out-of-range palette indices rather than rejecting
// them, so validate packed indices before performing the color expansion.
fn validate_palette_indices(encoded: &[u8], cancel: &AtomicBool) -> io::Result<()> {
    let mut decoder = png::Decoder::new(Cursor::new(encoded));
    decoder.set_limits(png::Limits { bytes: MAX_SAMPLES });
    decoder.set_transformations(png::Transformations::IDENTITY);
    let mut reader = decoder
        .read_info()
        .map_err(|_| invalid("Invalid PNG header"))?;
    if reader.info().color_type != png::ColorType::Indexed {
        return Ok(());
    }
    let info = reader.info();
    if info.interlaced {
        return Err(invalid("Interlaced palette is unsupported"));
    }
    let palette = info
        .palette
        .as_ref()
        .ok_or_else(|| invalid("PNG palette missing"))?;
    let count = palette.len() / 3;
    let bits = match info.bit_depth {
        png::BitDepth::One => 1usize,
        png::BitDepth::Two => 2,
        png::BitDepth::Four => 4,
        png::BitDepth::Eight => 8,
        _ => return Err(invalid("Invalid palette precision")),
    };
    let width = info.width as usize;
    let height = info.height as usize;
    let row = width
        .checked_mul(bits)
        .and_then(|n| n.checked_add(7))
        .map(|n| n / 8)
        .ok_or_else(|| invalid("PNG dimensions overflow"))?;
    let size = row
        .checked_mul(height)
        .filter(|v| *v <= MAX_SAMPLES)
        .ok_or_else(|| invalid("PNG samples exceed limit"))?;
    if size == 0 || reader.output_buffer_size() != size {
        return Err(invalid("PNG palette sample size differs"));
    }
    let mut packed = vec![0; size];
    reader
        .next_frame(&mut packed)
        .map_err(|_| invalid("PNG palette decoding failed"))?;
    for (y, line) in packed.chunks_exact(row).enumerate() {
        if y % 128 == 0 && cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "PNG verification cancelled",
            ));
        }
        for x in 0..width {
            let bit = x * bits;
            let shift = 8 - bits - bit % 8;
            let index = ((line[bit / 8] >> shift) & ((1u16 << bits) - 1) as u8) as usize;
            if index >= count {
                return Err(invalid("PNG palette index out of range"));
            }
        }
    }
    Ok(())
}

fn decode(encoded: &[u8], cancel: &AtomicBool, sample_limit: usize) -> io::Result<Samples> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "PNG verification cancelled",
        ));
    }
    validate_palette_indices(encoded, cancel)?;
    let mut decoder = png::Decoder::new(Cursor::new(encoded));
    decoder.set_limits(png::Limits { bytes: MAX_SAMPLES });
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder
        .read_info()
        .map_err(|_| invalid("PNG sample header is invalid"))?;
    let interlaced = reader.info().interlaced;
    let (color, depth) = reader.output_color_type();
    if !matches!(
        color,
        png::ColorType::Rgb
            | png::ColorType::Rgba
            | png::ColorType::Grayscale
            | png::ColorType::GrayscaleAlpha
    ) || !matches!(depth, png::BitDepth::Eight | png::BitDepth::Sixteen)
        || (interlaced && reader.output_buffer_size() > MAX_SAMPLES)
    {
        return Err(invalid("Unsupported PNG sample format"));
    }
    let count = reader.output_buffer_size();
    if count == 0 || count > sample_limit {
        return Err(invalid("Decoded PNG samples exceed verification limit"));
    }
    let mut bytes = vec![0; count];
    if count > MAX_SAMPLES {
        // Check cancellation between rows for admitted large still images.
        let (width, height) = (reader.info().width, reader.info().height);
        if reader.info().animation_control.is_some() {
            return Err(invalid("Unexpected animated PNG"));
        }
        let stride = reader.output_line_size(width);
        for dest in bytes.chunks_exact_mut(stride) {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "PNG verification cancelled"));
            }
            let row = reader.next_row().map_err(|_| invalid("PNG sample decoding failed"))?
                .filter(|row| row.data().len() == stride)
                .ok_or_else(|| invalid("Incomplete PNG samples"))?;
            dest.copy_from_slice(row.data());
        }
        if reader.next_row().map_err(|_| invalid("PNG sample decoding failed"))?.is_some() {
            return Err(invalid("Excess PNG samples"));
        }
        return Ok(Samples { width, height, depth, color, bytes });
    }
    let frame = reader
        .next_frame(&mut bytes)
        .map_err(|_| invalid("PNG sample decoding failed"))?;
    if frame.buffer_size() != count {
        return Err(invalid("Incomplete PNG samples"));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "PNG verification cancelled",
        ));
    }
    Ok(Samples {
        width: frame.width,
        height: frame.height,
        depth: frame.bit_depth,
        color: frame.color_type,
        bytes,
    })
}
pub fn compare(
    source: &Path,
    output: &[u8],
    lossless: bool,
    cancel: &AtomicBool,
) -> io::Result<bool> {
    compare_file(source, output, Comparison {
        exact_color: lossless,
        exact_alpha: true,
        keep_invisible: true,
    }, cancel)
}

pub(crate) struct Comparison {
    pub exact_color: bool,
    pub exact_alpha: bool,
    pub keep_invisible: bool,
}

pub(crate) fn compare_file(
    source: &Path,
    output: &[u8],
    comparison: Comparison,
    cancel: &AtomicBool,
) -> io::Result<bool> {
    compare_file_with_limits(source, output, comparison, cancel, STANDARD)
}

pub(crate) fn compare_file_with_limits(
    source: &Path, output: &[u8], comparison: Comparison, cancel: &AtomicBool, limits: Limits,
) -> io::Result<bool> {
    let mut bytes = Vec::new();
    File::open(source)?
        .take(limits.encoded as u64 + 1)
        .read_to_end(&mut bytes)?;
    compare_bounded(&bytes, output, comparison, cancel, limits)
}

pub(crate) fn compare_encoded(source: &[u8], output: &[u8], comparison: Comparison, cancel: &AtomicBool) -> io::Result<bool> {
    compare_bounded(source, output, comparison, cancel, STANDARD)
}

fn compare_bounded(source: &[u8], output: &[u8], comparison: Comparison, cancel: &AtomicBool, limits: Limits) -> io::Result<bool> {
    if source.len() > limits.encoded || output.len() > limits.encoded {
        return Err(invalid("PNG exceeds verification size limit"));
    }
    let original = decode(source, cancel, limits.samples)?;
    let converted = decode(output, cancel, limits.samples)?;
    // Encoders may omit an alpha channel when every source pixel is opaque.
    // Prove opacity from decoded samples before treating the layouts as equivalent.
    let omitted_alpha = matches!((original.color, converted.color),
        (png::ColorType::Rgba, png::ColorType::Rgb)
        | (png::ColorType::GrayscaleAlpha, png::ColorType::Grayscale));
    if omitted_alpha && original.width == converted.width && original.height == converted.height
        && original.depth == converted.depth {
        let sample_bytes = if original.depth == png::BitDepth::Sixteen { 2 } else { 1 };
        let color_channels = if original.color == png::ColorType::Rgba { 3 } else { 1 };
        let color_bytes = color_channels * sample_bytes;
        let source_stride = color_bytes + sample_bytes;
        if original.bytes.len() / source_stride != converted.bytes.len() / color_bytes {
            return Err(invalid("Decoded PNG geometry, alpha or precision differs"));
        }
        for (index, (source_pixel, output_pixel)) in original.bytes.chunks_exact(source_stride)
            .zip(converted.bytes.chunks_exact(color_bytes)).enumerate() {
            if index % 4096 == 0 && cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "PNG verification cancelled"));
            }
            if source_pixel[color_bytes..].iter().any(|&byte| byte != 255) {
                return Err(invalid("PNG output omitted non-opaque alpha"));
            }
            if comparison.exact_color && source_pixel[..color_bytes] != *output_pixel {
                return Err(invalid("Lossless PNG samples differ"));
            }
        }
        return Ok(true);
    }
    if original.width != converted.width
        || original.height != converted.height
        || original.depth != converted.depth
        || original.color != converted.color
        || original.bytes.len() != converted.bytes.len()
    {
        return Err(invalid("Decoded PNG geometry, alpha or precision differs"));
    }
    if matches!(original.color, png::ColorType::Rgba | png::ColorType::GrayscaleAlpha) {
        let bytes_per_sample = if original.depth == png::BitDepth::Sixteen {
            2
        } else {
            1
        };
        let channels = if original.color == png::ColorType::Rgba {
            4
        } else {
            2
        };
        let color_bytes = bytes_per_sample * (channels - 1);
        let stride = color_bytes + bytes_per_sample;
        for (index, (a, b)) in original
            .bytes
            .chunks_exact(stride)
            .zip(converted.bytes.chunks_exact(stride))
            .enumerate()
        {
            if index % 4096 == 0 && cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "PNG verification cancelled",
                ));
            }
            let source_alpha = &a[color_bytes..];
            if comparison.exact_alpha && source_alpha != &b[color_bytes..] {
                return Err(invalid("PNG alpha samples differ"));
            }
            let check_color = comparison.keep_invisible || source_alpha.iter().any(|byte| *byte != 0);
            if comparison.exact_color && check_color && a[..color_bytes] != b[..color_bytes] {
                return Err(invalid("Lossless PNG samples differ"));
            }
        }
    } else if comparison.exact_color && original.bytes != converted.bytes {
        return Err(invalid("Lossless PNG samples differ"));
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admitted_png_budget_covers_large_samples_and_bounds_decoder_capture() {
        let mut info = crate::verification::SourceInfo {
            width: 8192, height: 8192, orientation: 1, frames: 1, depth: 16,
            has_alpha: true, alpha_proven_opaque: false, colorspace: "sRGB".into(),
            profiles: vec![], source_srgb_proven: true,
        };
        let limits = Limits::for_batch(info.width.into(), info.height.into()).unwrap();
        assert!(STANDARD.decoder_limit(&info).is_err());
        assert_eq!(limits.decoder_limit(&info).unwrap(), 577 * 1024 * 1024);
        info.colorspace = "sRGB-gray".into();
        info.has_alpha = false;
        assert_eq!(limits.decoder_limit(&info).unwrap(), 145 * 1024 * 1024);
        info.depth = 8;
        info.has_alpha = true;
        assert_eq!(limits.decoder_limit(&info).unwrap(), 145 * 1024 * 1024);
        assert!(Limits::for_batch(8193, 8192).is_err());
        assert!(Limits::for_batch(u64::MAX, 2).is_err());
        assert!(Limits::for_batch(0, 10).is_err());
    }
    fn png(pixels: &[u8], depth: png::BitDepth, color: png::ColorType) -> Vec<u8> {
        let mut result = Vec::new();
        {
            let mut e = png::Encoder::new(&mut result, 1, 1);
            e.set_color(color);
            e.set_depth(depth);
            e.write_header().unwrap().write_image_data(pixels).unwrap();
        }
        result
    }
    #[test]
    fn indexed_decoder_rejects_out_of_range_palette_entries() {
        let mut bytes = Vec::new();
        {
            let mut e = png::Encoder::new(&mut bytes, 1, 1);
            e.set_color(png::ColorType::Indexed);
            e.set_depth(png::BitDepth::Eight);
            e.set_palette(vec![0, 0, 0]);
            e.write_header().unwrap().write_image_data(&[3]).unwrap();
        }
        assert!(decode(&bytes, &AtomicBool::new(false), MAX_SAMPLES).is_err());
    }
    #[test]
    fn transparency_overrides_relax_only_the_requested_samples() {
        let cancel = AtomicBool::new(false);
        let rgba = |pixel: [u8; 4]| png(&pixel, png::BitDepth::Eight, png::ColorType::Rgba);
        let options = |exact_alpha, keep_invisible| Comparison { exact_color: true, exact_alpha, keep_invisible };
        let transparent = rgba([1, 2, 3, 0]);
        let different_rgb = rgba([4, 5, 6, 0]);
        assert!(compare_encoded(&transparent, &different_rgb, options(true, true), &cancel).is_err());
        assert!(compare_encoded(&transparent, &different_rgb, options(true, false), &cancel).is_ok());
        let translucent = rgba([1, 2, 3, 50]);
        let different_alpha = rgba([1, 2, 3, 52]);
        assert!(compare_encoded(&translucent, &different_alpha, options(true, false), &cancel).is_err());
        assert!(compare_encoded(&translucent, &different_alpha, options(false, false), &cancel).is_ok());
        assert!(compare_encoded(&translucent, &different_rgb, options(false, false), &cancel).is_err());
    }
    #[test]
    fn omitted_alpha_requires_opaque_source_and_preserves_lossless_samples() {
        let root = std::env::temp_dir().join(format!("png-alpha-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("in.png");
        let cancel = AtomicBool::new(false);
        for depth in [png::BitDepth::Eight, png::BitDepth::Sixteen] {
            let bytes = if depth == png::BitDepth::Eight { 1 } else { 2 };
            let mut pixel = vec![42; 4 * bytes];
            pixel[3 * bytes..].fill(255);
            std::fs::write(&source, png(&pixel, depth, png::ColorType::Rgba)).unwrap();
            let output = png(&pixel[..3 * bytes], depth, png::ColorType::Rgb);
            assert!(compare(&source, &output, true, &cancel).is_ok());
            let mut altered = pixel[..3 * bytes].to_vec();
            altered[0] ^= 1;
            assert!(compare(&source, &png(&altered, depth, png::ColorType::Rgb), true, &cancel).is_err());
            pixel[3 * bytes] = 254;
            std::fs::write(&source, png(&pixel, depth, png::ColorType::Rgba)).unwrap();
            assert!(compare(&source, &output, false, &cancel).is_err());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_changed_lossless_samples_and_changed_lossy_alpha() {
        let root = std::env::temp_dir().join(format!("png-samples-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("in.png");
        let cancel = AtomicBool::new(false);
        for color in [png::ColorType::Rgba, png::ColorType::GrayscaleAlpha] {
            for depth in [png::BitDepth::Eight, png::BitDepth::Sixteen] {
                let channels = if color == png::ColorType::Rgba { 4 } else { 2 };
                let bytes_per_sample = if depth == png::BitDepth::Eight { 1 } else { 2 };
                let a: Vec<u8> = (0..channels * bytes_per_sample)
                    .map(|v| (v * 19 + 10) as u8)
                    .collect();
                std::fs::write(&source, png(&a, depth, color)).unwrap();
                assert!(compare(&source, &png(&a, depth, color), true, &cancel).is_ok());
                let mut gray = a.clone();
                gray[0] ^= 1;
                assert!(compare(&source, &png(&gray, depth, color), true, &cancel).is_err());
                assert!(compare(&source, &png(&gray, depth, color), false, &cancel).is_ok());
                let mut alpha = a.clone();
                *alpha.last_mut().unwrap() ^= 1;
                assert!(compare(&source, &png(&alpha, depth, color), false, &cancel).is_err());
            }
        }
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            compare(&source, &[], true, &cancel).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
