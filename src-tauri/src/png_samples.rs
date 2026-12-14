//! Bounded independent PNG sample decoding and lossless/alpha comparison.
use std::{
    fs::File,
    io::{self, Cursor, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
const MAX_ENCODED: u64 = 64 * 1024 * 1024;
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

fn decode(encoded: &[u8], cancel: &AtomicBool) -> io::Result<Samples> {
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
        || interlaced
    {
        return Err(invalid("Unsupported PNG sample format"));
    }
    let count = reader.output_buffer_size();
    if count == 0 || count > MAX_SAMPLES {
        return Err(invalid("Decoded PNG samples exceed verification limit"));
    }
    let mut bytes = vec![0; count];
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
) -> io::Result<()> {
    let mut bytes = Vec::new();
    File::open(source)?
        .take(MAX_ENCODED + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_ENCODED || output.len() as u64 > MAX_ENCODED {
        return Err(invalid("PNG exceeds verification size limit"));
    }
    let original = decode(&bytes, cancel)?;
    drop(bytes);
    let converted = decode(output, cancel)?;
    if original.width != converted.width
        || original.height != converted.height
        || original.depth != converted.depth
        || original.color != converted.color
        || original.bytes.len() != converted.bytes.len()
    {
        return Err(invalid("Decoded PNG geometry, alpha or precision differs"));
    }
    if lossless && original.bytes != converted.bytes {
        return Err(invalid("Lossless PNG samples differ"));
    }
    if !lossless
        && matches!(
            original.color,
            png::ColorType::Rgba | png::ColorType::GrayscaleAlpha
        )
    {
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
        let stride = bytes_per_sample * channels;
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
            if a[(channels - 1) * bytes_per_sample..] != b[(channels - 1) * bytes_per_sample..] {
                return Err(invalid("Lossy PNG alpha samples differ"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(decode(&bytes, &AtomicBool::new(false)).is_err());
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
