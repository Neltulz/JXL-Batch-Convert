//! Bounded, independently decoded single-frame unprofiled GIF reference.
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
const MAX_BYTES: usize = 12 * 1024 * 1024;
pub(crate) struct Pixels {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "GIF animation, transparency or metadata needs review",
    )
}
pub(crate) fn read(path: &Path, cancel: &AtomicBool) -> io::Result<Pixels> {
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_BYTES as u64 {
        return Err(invalid());
    }
    let mut data = Vec::new();
    file.take((MAX_BYTES + 1) as u64).read_to_end(&mut data)?;
    if data.len() > MAX_BYTES {
        return Err(invalid());
    }
    decode(&data, cancel)
}
fn decode(data: &[u8], cancel: &AtomicBool) -> io::Result<Pixels> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "GIF decoding cancelled",
        ));
    }
    if data.len() < 13
        || !matches!(&data[..6], b"GIF87a" | b"GIF89a")
        || data[10] & 0x80 == 0
        || data[10] & 0x08 != 0
        || data[12] != 0
    {
        return Err(invalid());
    }
    let width = u16::from_le_bytes([data[6], data[7]]) as u32;
    let height = u16::from_le_bytes([data[8], data[9]]) as u32;
    let count = (width as usize)
        .checked_mul(height as usize)
        .filter(|n| *n > 0 && *n <= MAX_BYTES / 3)
        .ok_or_else(invalid)?;
    let palette_count = 1usize << ((data[10] & 7) + 1);
    let palette_end = 13usize.checked_add(palette_count * 3).ok_or_else(invalid)?;
    let palette = data.get(13..palette_end).ok_or_else(invalid)?;
    let mut pos = palette_end;
    // A single optional nontransparent, nonanimated graphics control extension.
    if data.get(pos..pos + 2) == Some(&[0x21, 0xf9]) {
        let g = data.get(pos..pos + 8).ok_or_else(invalid)?;
        if g[2] != 4
            || g[3] & 0xe3 != 0
            || ((g[3] >> 2) & 7) > 1
            || g[4] != 0
            || g[5] != 0
            || g[6] != 0
            || g[7] != 0
        {
            return Err(invalid());
        }
        pos += 8;
    }
    let desc = data.get(pos..pos + 10).ok_or_else(invalid)?;
    if desc[0] != 0x2c
        || desc[1..5] != [0; 4]
        || u16::from_le_bytes([desc[5], desc[6]]) as u32 != width
        || u16::from_le_bytes([desc[7], desc[8]]) as u32 != height
        || desc[9] != 0
    {
        return Err(invalid());
    }
    pos += 10;
    let code = *data.get(pos).ok_or_else(invalid)?;
    pos += 1;
    if !(2..=8).contains(&code) {
        return Err(invalid());
    }
    let mut compressed = Vec::new();
    loop {
        let len = *data.get(pos).ok_or_else(invalid)? as usize;
        pos += 1;
        if len == 0 {
            break;
        }
        let end = pos.checked_add(len).ok_or_else(invalid)?;
        compressed.extend_from_slice(data.get(pos..end).ok_or_else(invalid)?);
        pos = end;
        if compressed.len() > MAX_BYTES {
            return Err(invalid());
        }
    }
    // Any following extension/frame is ambiguous or animated.
    if data.get(pos..) != Some(&[0x3b]) {
        return Err(invalid());
    }
    let mut output = vec![0u8; count + 1];
    let mut decoder = weezl::decode::Decoder::new(weezl::BitOrder::Lsb, code);
    let mut input_pos = 0;
    let mut output_pos = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "GIF decoding cancelled",
            ));
        }
        let r = decoder.decode_bytes(&compressed[input_pos..], &mut output[output_pos..]);
        input_pos += r.consumed_in;
        output_pos += r.consumed_out;
        match r.status.map_err(|_| invalid())? {
            weezl::LzwStatus::Done => break,
            weezl::LzwStatus::NoProgress => return Err(invalid()),
            weezl::LzwStatus::Ok => {}
        }
        if output_pos > count || (r.consumed_in == 0 && r.consumed_out == 0) {
            return Err(invalid());
        }
    }
    if output_pos != count || input_pos != compressed.len() {
        return Err(invalid());
    }
    let mut pixels = Vec::with_capacity(count * 3);
    for (i, &index) in output[..count].iter().enumerate() {
        if i % 4096 == 0 && cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "GIF decoding cancelled",
            ));
        }
        let offset = index as usize * 3;
        pixels.extend_from_slice(palette.get(offset..offset + 3).ok_or_else(invalid)?);
    }
    Ok(Pixels {
        width,
        height,
        pixels,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn fixture(indices: &[u8]) -> Vec<u8> {
        let mut data = b"GIF89a".to_vec();
        data.extend_from_slice(&[2, 0, 1, 0, 0x80, 0, 0]);
        data.extend_from_slice(&[255, 0, 0, 0, 0, 255]);
        data.extend_from_slice(&[0x2c, 0, 0, 0, 0, 2, 0, 1, 0, 0, 2]);
        let encoded = weezl::encode::Encoder::new(weezl::BitOrder::Lsb, 2)
            .encode(indices)
            .unwrap();
        data.push(encoded.len() as u8);
        data.extend(encoded);
        data.extend([0, 0x3b]);
        data
    }
    #[test]
    fn parses_one_opaque_palette_frame_exactly() {
        let p = decode(&fixture(&[0, 1]), &AtomicBool::new(false)).unwrap();
        assert_eq!(p.pixels, [255, 0, 0, 0, 0, 255]);
    }
    #[test]
    fn rejects_multiple_frames_extensions_bad_indices_and_truncation() {
        let c = AtomicBool::new(false);
        let mut x = fixture(&[0, 1]);
        x.pop();
        x.extend_from_slice(&fixture(&[0, 1])[19..]);
        assert!(decode(&x, &c).is_err());
        let mut x = fixture(&[0, 1]);
        x.splice(19..19, [0x21, 0xf9, 4, 1, 0, 0, 0, 0]);
        assert!(decode(&x, &c).is_err());
        assert!(decode(&fixture(&[0, 2]), &c).is_err());
        assert!(decode(&fixture(&[0]), &c).is_err());
    }
}
