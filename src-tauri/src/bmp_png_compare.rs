//! Narrow, independent PNG RGB sample comparison for a decoded BMP. This is
//! not an original-file action or an authorization to publish a conversion.
use crate::{bmp_verify::BmpRgb, source_identity::SourceSnapshot};
use std::{
    fs::File,
    io::{self, Cursor, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
const MAX_BYTES: u64 = 64 * 1024 * 1024;
fn bad(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Requires a single non-interlaced RGB8 PNG with an explicit sRGB chunk and
/// only canonical sRGB gamma/chromaticity chunks, and no profile or
/// transparency chunks. The BMP reader already
/// normalizes both row orientations to top-down RGB.
pub fn compare(expected: &BmpRgb, png_path: &Path, cancel: &AtomicBool) -> io::Result<()> {
    if !png_path.is_absolute() {
        return Err(bad("PNG path must be absolute"));
    }
    let snapshot = SourceSnapshot::capture(png_path, cancel)?;
    if snapshot.identity.size > MAX_BYTES {
        return Err(bad("PNG exceeds byte limit"));
    }
    let mut bytes = Vec::new();
    File::open(png_path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(bad("PNG exceeds byte limit"));
    }
    compare_bytes(expected, &bytes, cancel)?;
    snapshot.assert_unchanged(cancel)
}
pub fn compare_bytes(expected: &BmpRgb, bytes: &[u8], cancel: &AtomicBool) -> io::Result<()> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(bad("PNG exceeds byte limit"));
    }
    validate_chunks(bytes)?;
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_limits(png::Limits {
        bytes: MAX_BYTES as usize,
    });
    let mut reader = decoder.read_info().map_err(|_| bad("Invalid PNG"))?;
    let info = reader.info();
    if info.width != expected.width
        || info.height != expected.height
        || info.color_type != png::ColorType::Rgb
        || info.bit_depth != png::BitDepth::Eight
        || info.interlaced
    {
        return Err(bad(
            "PNG dimensions, depth, channels or orientation unsupported",
        ));
    }
    let size = (u64::from(info.width))
        .checked_mul(u64::from(info.height))
        .and_then(|v| v.checked_mul(3))
        .filter(|v| *v <= MAX_BYTES)
        .ok_or_else(|| bad("PNG dimensions exceed decoded byte limit"))? as usize;
    if expected.pixels.len() != size || reader.output_buffer_size() != size {
        return Err(bad("RGB sample count mismatch"));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Comparison cancelled",
        ));
    }
    let mut decoded = vec![0; size];
    let frame = reader
        .next_frame(&mut decoded)
        .map_err(|_| bad("PNG pixel decode failed"))?;
    if frame.buffer_size() != size || decoded != expected.pixels {
        return Err(bad("Decoded PNG RGB samples differ from BMP"));
    }
    Ok(())
}

fn validate_chunks(data: &[u8]) -> io::Result<()> {
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(bad("Invalid PNG signature"));
    }
    let mut at = 8usize;
    let (mut header, mut srgb, mut idat, mut end, mut gamma, mut chroma) =
        (false, false, false, false, false, false);
    while at < data.len() {
        if data.len() - at < 12 {
            return Err(bad("Truncated PNG chunk"));
        }
        let n = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let next = at
            .checked_add(12)
            .and_then(|v| v.checked_add(n))
            .filter(|v| *v <= data.len())
            .ok_or_else(|| bad("Invalid PNG chunk size"))?;
        let kind = &data[at + 4..at + 8];
        let body = &data[at + 8..next - 4];
        let mut crc = !0u32;
        for byte in &data[at + 4..next - 4] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        if !crc != u32::from_be_bytes(data[next - 4..next].try_into().unwrap()) {
            return Err(bad("PNG checksum mismatch"));
        }
        match kind {
            b"IHDR" if at == 8 && !header && n == 13 => header = true,
            b"sRGB" if header && !srgb && !idat && n == 1 && body[0] <= 3 => srgb = true,
            b"gAMA" if header && srgb && !gamma && !idat && body == 45455u32.to_be_bytes() => {
                gamma = true
            }
            b"cHRM"
                if header
                    && srgb
                    && !chroma
                    && !idat
                    && n == 32
                    && body
                        .chunks_exact(4)
                        .map(|v| u32::from_be_bytes(v.try_into().unwrap()))
                        .eq([31270, 32900, 64000, 33000, 30000, 60000, 15000, 6000]) =>
            {
                chroma = true
            }
            b"IDAT" if header && srgb && !end => idat = true,
            b"IEND" if idat && n == 0 && next == data.len() => end = true,
            _ => return Err(bad("Unsupported PNG metadata or chunk ordering")),
        }
        at = next;
    }
    if !header || !srgb || !idat || !end {
        return Err(bad("Incomplete PNG"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn fixture(color: png::ColorType, depth: png::BitDepth, srgb: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut e = png::Encoder::new(&mut bytes, 1, 1);
            e.set_color(color);
            e.set_depth(depth);
            if srgb {
                e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            }
            let mut w = e.write_header().unwrap();
            let pixel = match color {
                png::ColorType::Rgba => vec![255, 0, 0, 255],
                _ => vec![255, 0, 0],
            };
            w.write_image_data(&pixel).unwrap();
        }
        bytes
    }
    #[test]
    fn matches_rgb_and_rejects_different_pixels() {
        let root = std::env::temp_dir().join(format!("jxl-bmp-png-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let path = root.join("p.png");
        fs::write(
            &path,
            fixture(png::ColorType::Rgb, png::BitDepth::Eight, true),
        )
        .unwrap();
        let mut bmp = BmpRgb {
            width: 1,
            height: 1,
            pixels: vec![255, 0, 0],
        };
        compare(&bmp, &path, &AtomicBool::new(false)).unwrap();
        bmp.pixels[0] = 254;
        assert!(compare(&bmp, &path, &AtomicBool::new(false)).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_alpha_untagged_crc_and_cancellation() {
        let root = std::env::temp_dir().join(format!("jxl-bmp-png-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let path = root.join("p.png");
        let bmp = BmpRgb {
            width: 1,
            height: 1,
            pixels: vec![255, 0, 0],
        };
        for bytes in [
            fixture(png::ColorType::Rgba, png::BitDepth::Eight, true),
            fixture(png::ColorType::Rgb, png::BitDepth::Eight, false),
        ] {
            fs::write(&path, bytes).unwrap();
            assert!(compare(&bmp, &path, &AtomicBool::new(false)).is_err());
        }
        let mut bytes = fixture(png::ColorType::Rgb, png::BitDepth::Eight, true);
        let index = bytes.len() - 1;
        bytes[index] ^= 1;
        fs::write(&path, bytes).unwrap();
        assert!(compare(&bmp, &path, &AtomicBool::new(false)).is_err());
        assert_eq!(
            compare(&bmp, &path, &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        fs::remove_dir_all(root).unwrap();
    }
}
