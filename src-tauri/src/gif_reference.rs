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
    let palette_count = if data[10] & 0x80 != 0 {
        1usize << ((data[10] & 7) + 1)
    } else {
        0
    };
    let palette_end = 13usize.checked_add(palette_count * 3).ok_or_else(invalid)?;
    let global_palette = data.get(13..palette_end).ok_or_else(invalid)?;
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
        || desc[9] & 0x38 != 0
    {
        return Err(invalid());
    }
    let flags = desc[9];
    pos += 10;
    let palette = if flags & 0x80 != 0 {
        let size = 3 * (1usize << ((flags & 7) + 1));
        let end = pos.checked_add(size).ok_or_else(invalid)?;
        let palette = data.get(pos..end).ok_or_else(invalid)?;
        pos = end;
        palette
    } else {
        global_palette
    };
    if palette.is_empty() {
        return Err(invalid());
    }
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
    let mut pixels = vec![0; count * 3];
    let mut rows = Vec::with_capacity(height as usize);
    if flags & 0x40 != 0 {
        for (start, step) in [(0, 8), (4, 8), (2, 4), (1, 2)] {
            rows.extend((start..height as usize).step_by(step));
        }
    } else {
        rows.extend(0..height as usize);
    }
    for (i, &index) in output[..count].iter().enumerate() {
        if i % 4096 == 0 && cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "GIF decoding cancelled",
            ));
        }
        let offset = index as usize * 3;
        let dest = (rows[i / width as usize] * width as usize + i % width as usize) * 3;
        pixels[dest..dest + 3]
            .copy_from_slice(palette.get(offset..offset + 3).ok_or_else(invalid)?);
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
    fn decodes_all_interlace_passes_in_row_order() {
        // Every row has a unique palette index, including both rows in pass one.
        let mut data = b"GIF89a".to_vec();
        data.extend_from_slice(&[1, 0, 9, 0, 0x83, 0, 0]);
        for index in 0..16u8 {
            data.extend_from_slice(&[index, 0, 0]);
        }
        data.extend_from_slice(&[0x2c, 0, 0, 0, 0, 1, 0, 9, 0, 0x40, 4]);
        let encoded = weezl::encode::Encoder::new(weezl::BitOrder::Lsb, 4)
            .encode(&[0, 8, 4, 2, 6, 1, 3, 5, 7])
            .unwrap();
        data.push(encoded.len() as u8);
        data.extend(encoded);
        data.extend([0, 0x3b]);
        let expected: Vec<u8> = (0..9).flat_map(|row| [row, 0, 0]).collect();
        assert_eq!(
            decode(&data, &AtomicBool::new(false)).unwrap().pixels,
            expected
        );
    }
    #[cfg(windows)]
    #[test]
    fn decodes_real_interlaced_gif_with_local_palette() {
        let root = std::env::temp_dir().join(format!("gif-interlace-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let ppm = root.join("source.ppm");
        let gif = root.join("source.gif");
        let mut image = b"P6\n3 9\n255\n".to_vec();
        let mut expected = Vec::new();
        for y in 0..9 {
            for x in 0..3 {
                expected.extend_from_slice(&[y as u8 * 25, x as u8 * 50, 0]);
            }
        }
        image.extend_from_slice(&expected);
        std::fs::write(&ppm, image).unwrap();
        let magick = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/imagemagick/magick.exe");
        assert!(std::process::Command::new(magick)
            .arg(&ppm)
            .args(["-interlace", "GIF"])
            .arg(&gif)
            .status()
            .unwrap()
            .success());
        let bytes = std::fs::read(&gif).unwrap();
        let decoded = decode(&bytes, &AtomicBool::new(false)).unwrap();
        assert_eq!(decoded.pixels, expected);
        let table_size = 3 * (1usize << ((bytes[10] & 7) + 1));
        let table_end = 13 + table_size;
        let descriptor = if bytes[table_end..].starts_with(&[0x21, 0xf9]) {
            table_end + 8
        } else {
            table_end
        };
        assert_eq!(bytes[descriptor], 0x2c);
        assert_ne!(bytes[descriptor + 9] & 0x40, 0);
        let mut local = bytes.clone();
        let table = local.drain(13..table_end).collect::<Vec<_>>();
        local[10] &= 0x7f;
        let local_descriptor = descriptor - table_size;
        local[local_descriptor + 9] |= 0x80 | (bytes[10] & 7);
        local.splice(local_descriptor + 10..local_descriptor + 10, table);
        assert_eq!(
            decode(&local, &AtomicBool::new(false)).unwrap().pixels,
            expected
        );
        std::fs::write(&gif, &local).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let cancel = AtomicBool::new(false);
        let identity = crate::source_identity::SourceSnapshot::capture(&gif, &cancel)
            .unwrap()
            .identity;
        let stage = crate::pixel_conversion::convert_gif(
            &gif,
            &root,
            &root.join("journal"),
            &root,
            crate::pixel_conversion::Tools {
                encoder: &bin.join("cjxl.exe"),
                decoder: &bin.join("djxl.exe"),
                inspector: &bin.join("jxlinfo.exe"),
            },
            true,
            &cancel,
            std::time::Duration::from_secs(30),
            &identity,
            Some(16 * 1024 * 1024),
            &crate::pixel_conversion::PngEncoding::default(),
        )
        .unwrap();
        let destination = root.join("result.jxl");
        crate::output_commit::commit_gif(stage, &gif, &destination, &cancel, None).unwrap();
        assert!(destination.is_file());
        assert_eq!(std::fs::read(&gif).unwrap(), local);
        std::fs::remove_dir_all(root).unwrap();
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
