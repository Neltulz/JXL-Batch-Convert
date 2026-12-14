//! Independent, narrow BMP sample reader. Accepts only uncompressed 24-bit
//! BITMAPINFOHEADER images with no palettes, gaps, or trailing data. This is
//! not a conversion, IPC endpoint, or authority to act on an original.
//! A safe conversion still needs a locked, identity-bound scratch pipeline,
//! explicit sRGB assumption, exact independent comparison of decoded JXL RGB
//! samples against these BMP samples, and a sealed ConvertedStage constructor
//! bound to the BMP source. The existing raster decoder emits 16-bit RGBA PNG,
//! which is not compatible with the restricted 8-bit RGB PNG conversion path.
use crate::source_identity::SourceSnapshot;
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
const LIMIT: u64 = 256 * 1024 * 1024;
#[derive(Debug, PartialEq, Eq)]
pub struct BmpRgb {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}
fn bad(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn le16(bytes: &[u8]) -> u16 {
    u16::from_le_bytes(bytes.try_into().unwrap())
}
fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().unwrap())
}

pub fn read_bmp(source: &Path, cancel: &AtomicBool) -> io::Result<BmpRgb> {
    if !source.is_absolute() {
        return Err(bad("BMP path must be absolute"));
    }
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if snapshot.identity.size > LIMIT {
        return Err(bad("BMP exceeds size limit"));
    }
    let mut bytes = Vec::new();
    File::open(source)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    snapshot.assert_unchanged(cancel)?;
    parse(&bytes, cancel)
}

fn parse(data: &[u8], cancel: &AtomicBool) -> io::Result<BmpRgb> {
    if data.len() < 54
        || &data[..2] != b"BM"
        || le32(&data[2..6]) as usize != data.len()
        || le16(&data[6..8]) != 0
        || le16(&data[8..10]) != 0
        || le32(&data[10..14]) != 54
        || le32(&data[14..18]) != 40
        || le16(&data[26..28]) != 1
        || le16(&data[28..30]) != 24
        || le32(&data[30..34]) != 0
        || le32(&data[46..50]) != 0
        || le32(&data[50..54]) != 0
    {
        return Err(bad("Unsupported BMP header"));
    }
    let width = i32::from_le_bytes(data[18..22].try_into().unwrap());
    let signed_height = i32::from_le_bytes(data[22..26].try_into().unwrap());
    if width <= 0 || signed_height == 0 || signed_height == i32::MIN {
        return Err(bad("Invalid BMP dimensions"));
    }
    let width = width as usize;
    let height = signed_height.unsigned_abs() as usize;
    let row = width
        .checked_mul(3)
        .ok_or_else(|| bad("BMP row overflow"))?;
    let stride = row
        .checked_add(3)
        .map(|v| v & !3)
        .ok_or_else(|| bad("BMP stride overflow"))?;
    let image_size = stride
        .checked_mul(height)
        .ok_or_else(|| bad("BMP size overflow"))?;
    if image_size as u64 > LIMIT
        || image_size.checked_add(54) != Some(data.len())
        || !matches!(le32(&data[34..38]), 0) && le32(&data[34..38]) as usize != image_size
    {
        return Err(bad("Invalid BMP pixel data size"));
    }
    let mut pixels = Vec::with_capacity(
        row.checked_mul(height)
            .ok_or_else(|| bad("BMP size overflow"))?,
    );
    for y in 0..height {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "BMP read cancelled",
            ));
        }
        let source_y = if signed_height > 0 { height - 1 - y } else { y };
        let start = 54 + source_y * stride;
        for bgr in data[start..start + row].chunks_exact(3) {
            pixels.extend_from_slice(&[bgr[2], bgr[1], bgr[0]]);
        }
    }
    Ok(BmpRgb {
        width: width as u32,
        height: height as u32,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn image(top_down: bool) -> Vec<u8> {
        let mut data = vec![0u8; 70];
        data[..2].copy_from_slice(b"BM");
        data[2..6].copy_from_slice(&70u32.to_le_bytes());
        data[10..14].copy_from_slice(&54u32.to_le_bytes());
        data[14..18].copy_from_slice(&40u32.to_le_bytes());
        data[18..22].copy_from_slice(&2i32.to_le_bytes());
        data[22..26].copy_from_slice(&(if top_down { -2i32 } else { 2i32 }).to_le_bytes());
        data[26..28].copy_from_slice(&1u16.to_le_bytes());
        data[28..30].copy_from_slice(&24u16.to_le_bytes());
        data[34..38].copy_from_slice(&16u32.to_le_bytes());
        let rows: [[u8; 8]; 2] = [
            [0, 0, 255, 0, 255, 0, 0, 0],
            [255, 0, 0, 255, 255, 255, 0, 0],
        ];
        if top_down {
            data[54..62].copy_from_slice(&rows[0]);
            data[62..70].copy_from_slice(&rows[1]);
        } else {
            data[54..62].copy_from_slice(&rows[1]);
            data[62..70].copy_from_slice(&rows[0]);
        }
        data
    }
    #[test]
    fn orientations_decode_identically() {
        let cancel = AtomicBool::new(false);
        let a = parse(&image(true), &cancel).unwrap();
        let b = parse(&image(false), &cancel).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.pixels, [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
    }
    #[test]
    fn rejects_truncation_compression_and_cancel() {
        let cancel = AtomicBool::new(false);
        let mut b = image(false);
        b.pop();
        assert!(parse(&b, &cancel).is_err());
        let mut b = image(false);
        b[30] = 1;
        assert!(parse(&b, &cancel).is_err());
        assert_eq!(
            parse(&image(false), &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }
    #[test]
    fn independent_imagemagick_decode_matches_samples() {
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/imagemagick/magick.exe");
        if !tool.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-bmp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("input.bmp");
        let raw = root.join("out.rgb");
        let bytes = image(false);
        std::fs::write(&path, &bytes).unwrap();
        let out = std::ffi::OsString::from(format!("RGB:{}", raw.display()));
        crate::process_runner::run_tool(
            &tool,
            &[path.as_os_str().into(), "-depth".into(), "8".into(), out],
            &AtomicBool::new(false),
            std::time::Duration::from_secs(20),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(&raw).unwrap(),
            read_bmp(&path, &AtomicBool::new(false)).unwrap().pixels
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_dir_all(root).unwrap();
    }
}
