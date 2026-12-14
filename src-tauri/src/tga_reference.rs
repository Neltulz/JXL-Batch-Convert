//! Bounded decoder for simple, unprofiled true-color TGA; no filesystem actions.
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
const LIMIT: usize = 12 * 1024 * 1024;
pub(crate) struct Pixels {
    pub width: u32,
    pub height: u32,
    pub alpha: bool,
    pub pixels: Vec<u8>,
}
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "TGA layout, alpha or metadata needs review",
    )
}
pub(crate) fn read(path: &Path, cancel: &AtomicBool) -> io::Result<Pixels> {
    let file = File::open(path)?;
    if file.metadata()?.len() > (LIMIT as u64 + 18 + 26) {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take((LIMIT + 18 + 27) as u64)
        .read_to_end(&mut bytes)?;
    decode(&bytes, cancel)
}
fn decode(data: &[u8], cancel: &AtomicBool) -> io::Result<Pixels> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "TGA decoding cancelled",
        ));
    }
    if data.len() < 18
        || data[0] != 0
        || data[1] != 0
        || !matches!(data[2], 2 | 10)
        || data[3..12].iter().any(|&v| v != 0)
        || data[17] & 0xc0 != 0
    {
        return Err(invalid());
    }
    let width = u16::from_le_bytes([data[12], data[13]]) as u32;
    let height = u16::from_le_bytes([data[14], data[15]]) as u32;
    let (stride, alpha) = match (data[16], data[17] & 15) {
        (24, 0) => (3usize, false),
        (32, 8) => (4usize, true),
        _ => return Err(invalid()),
    };
    let count = (width as usize)
        .checked_mul(height as usize)
        .filter(|v| *v > 0)
        .ok_or_else(invalid)?;
    let size = count
        .checked_mul(stride)
        .filter(|v| *v <= LIMIT)
        .ok_or_else(invalid)?;
    let mut pixels = vec![0; size];
    let mut cursor = 18usize;
    let mut produced = 0usize;
    while produced < count {
        if produced % 4096 == 0 && cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "TGA decoding cancelled",
            ));
        }
        let (n, repeat) = if data[2] == 10 {
            let b = *data.get(cursor).ok_or_else(invalid)?;
            cursor += 1;
            ((b as usize & 127) + 1, b & 128 != 0)
        } else {
            (count - produced, false)
        };
        if n > count - produced {
            return Err(invalid());
        }
        for i in 0..n {
            if i % 4096 == 0 && cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "TGA decoding cancelled",
                ));
            }
            let offset = if repeat {
                cursor
            } else {
                cursor
                    .checked_add(i.checked_mul(stride).ok_or_else(invalid)?)
                    .ok_or_else(invalid)?
            };
            let pixel = data
                .get(offset..offset.checked_add(stride).ok_or_else(invalid)?)
                .ok_or_else(invalid)?;
            let idx = produced + i;
            let mut x = idx % width as usize;
            let mut y = idx / width as usize;
            if data[17] & 0x10 != 0 {
                x = width as usize - 1 - x;
            }
            if data[17] & 0x20 == 0 {
                y = height as usize - 1 - y;
            }
            let out = (y * width as usize + x) * stride;
            pixels[out] = pixel[2];
            pixels[out + 1] = pixel[1];
            pixels[out + 2] = pixel[0];
            if alpha {
                pixels[out + 3] = pixel[3];
            }
        }
        cursor = cursor
            .checked_add(if repeat {
                stride
            } else {
                n.checked_mul(stride).ok_or_else(invalid)?
            })
            .ok_or_else(invalid)?;
        produced += n;
    }
    let tail = &data[cursor..];
    if !tail.is_empty()
        && !(tail.len() == 26 && tail[..8] == [0; 8] && &tail[8..] == b"TRUEVISION-XFILE.\0")
    {
        return Err(invalid());
    }
    // Header attribute bits do not establish straight versus associated alpha.
    if alpha && pixels.chunks_exact(4).any(|p| p[3] != 255) {
        return Err(invalid());
    }
    Ok(Pixels {
        width,
        height,
        alpha,
        pixels,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(typ: u8, bpp: u8, descriptor: u8, pixels: &[u8]) -> Vec<u8> {
        let mut h = vec![0; 18];
        h[2] = typ;
        h[12] = 2;
        h[14] = 1;
        h[16] = bpp;
        h[17] = descriptor;
        h.extend_from_slice(pixels);
        h
    }
    #[test]
    fn truecolor_orientation_rle_and_alpha_are_exact() {
        let c = AtomicBool::new(false);
        let p = decode(&fixture(2, 24, 0x20, &[3, 2, 1, 6, 5, 4]), &c).unwrap();
        assert_eq!(p.pixels, [1, 2, 3, 4, 5, 6]);
        let p = decode(&fixture(2, 24, 0x30, &[3, 2, 1, 6, 5, 4]), &c).unwrap();
        assert_eq!(p.pixels, [4, 5, 6, 1, 2, 3]);
        let p = decode(&fixture(10, 32, 0x28, &[0x81, 3, 2, 1, 255]), &c).unwrap();
        assert!(p.alpha);
        assert_eq!(p.pixels, [1, 2, 3, 255, 1, 2, 3, 255]);
        let mut with_footer = fixture(2, 24, 0x20, &[3, 2, 1, 6, 5, 4]);
        with_footer.extend_from_slice(&[0; 8]);
        with_footer.extend_from_slice(b"TRUEVISION-XFILE.\0");
        assert!(decode(&with_footer, &c).is_ok());
    }
    #[test]
    fn rejects_ambiguous_metadata_truncation_and_overrun() {
        let c = AtomicBool::new(false);
        assert!(decode(&fixture(2, 32, 0x20, &[0; 8]), &c).is_err());
        assert!(decode(&fixture(10, 32, 0x28, &[0x81, 3, 2, 1, 4]), &c).is_err());
        assert!(decode(&fixture(10, 24, 0x20, &[0x82, 0, 0, 0]), &c).is_err());
        assert!(decode(&fixture(2, 24, 0x20, &[0; 5]), &c).is_err());
        let mut p = fixture(2, 24, 0x20, &[0; 6]);
        p.extend_from_slice(b"metadata");
        assert!(decode(&p, &c).is_err());
    }
}
