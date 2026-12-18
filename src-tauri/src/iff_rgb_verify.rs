//! Narrow independent Maya IFF RGB sample reader. No IPC or publication authority.
//! Supported: uncompressed 8-bit RGB and 16-bit RGBA tiles in a strict FOR4/CIMG
//! container, square pixels and zero origin. All metadata and other layouts are rejected.
//! Format layout: Autodesk Maya IFF documentation; byte order/row placement are
//! cross-checked against independent KDE kimageformats and CinePaint readers.
//! https://download.autodesk.com/us/Maya/2009help/files/Maya_Image_File_Format__IFF_Introduction_to_the_image_library.htm
//! https://codebrowser.dev/kde/kimageformats/src/imageformats/chunks.cpp.html
//! https://fossies.org/linux/CinePaint/plugin/iff/iff.c
use std::io;
const LIMIT: usize = 16 * 1024 * 1024;
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Unsupported or invalid narrow Maya IFF",
    )
}
fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes.try_into().expect("fixed four-byte field"))
}
fn be16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes(bytes.try_into().expect("fixed two-byte field"))
}
#[derive(Debug, PartialEq, Eq)]
pub struct RgbImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}
/// Raw top-down RGBA samples, big-endian 16-bit per channel. Alpha association
/// is not asserted by this reader and requires a separate explicit policy.
#[derive(Debug, PartialEq, Eq)]
pub struct Rgba16Image {
    pub width: u32,
    pub height: u32,
    pub rgba_be: Vec<u8>,
}

/// Decode a strictly bounded uncompressed tile container. The per-pixel bitmap
/// rejects overlapping tiles and holes, regardless of tile order.
fn decode_tiles(data: &[u8], rgba16: bool) -> io::Result<(u32, u32, Vec<u8>)> {
    if data.len() < 80
        || data.len() > LIMIT
        || &data[..4] != b"FOR4"
        || &data[8..12] != b"CIMG"
        || be32(&data[4..8]) as usize != data.len() - 8
        || &data[12..16] != b"TBHD"
        || be32(&data[16..20]) != 32
    {
        return Err(invalid());
    }
    let w = be32(&data[20..24]);
    let h = be32(&data[24..28]);
    let tiles = be16(&data[38..40]) as usize;
    if w == 0
        || h == 0
        || w > 65536
        || h > 65536
        || be16(&data[28..30]) != 1
        || be16(&data[30..32]) != 1
        || be32(&data[32..36]) != if rgba16 { 3 } else { 1 }
        || be16(&data[36..38]) != if rgba16 { 1 } else { 0 }
        || tiles == 0
        || be32(&data[40..44]) != 0
        || data[44..52] != [0; 8]
        || &data[52..56] != b"FOR4"
        || &data[60..64] != b"TBMP"
        || be32(&data[56..60]) as usize != data.len() - 60
    {
        return Err(invalid());
    }
    let pixel_count = (w as usize).checked_mul(h as usize).ok_or_else(invalid)?;
    let bpp = if rgba16 { 8 } else { 3 };
    let size = pixel_count
        .checked_mul(bpp)
        .filter(|n| *n <= LIMIT)
        .ok_or_else(invalid)?;
    if tiles > pixel_count {
        return Err(invalid());
    }
    let mut pixels = vec![0u8; size];
    let mut covered = vec![false; pixel_count];
    let mut pos = 64usize;
    for tile_index in 0..tiles {
        let header = data
            .get(pos..pos.checked_add(16).ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        if &header[..4] != b"RGBA" {
            return Err(invalid());
        }
        let chunk = be32(&header[4..8]) as usize;
        let x0 = be16(&header[8..10]) as usize;
        let y0 = be16(&header[10..12]) as usize;
        let x1 = be16(&header[12..14]) as usize;
        let y1 = be16(&header[14..16]) as usize;
        if x0 > x1 || y0 > y1 || x1 >= w as usize || y1 >= h as usize {
            return Err(invalid());
        }
        let tile_w = x1 - x0 + 1;
        let tile_h = y1 - y0 + 1;
        let samples = tile_w
            .checked_mul(tile_h)
            .and_then(|n| n.checked_mul(bpp))
            .ok_or_else(invalid)?;
        let start = pos.checked_add(16).ok_or_else(invalid)?;
        let end = start.checked_add(samples).ok_or_else(invalid)?;
        let exact = samples.checked_add(8).ok_or_else(invalid)?;
        // OIIO rounds the final chunk's declared length up, but omits its
        // trailing padding bytes. Accept only that bounded final-tile form.
        let rounded = exact.checked_add((4 - exact % 4) % 4).ok_or_else(invalid)?;
        if chunk != exact && !(tile_index + 1 == tiles && end == data.len() && chunk == rounded) {
            return Err(invalid());
        }
        let tile = data.get(start..end).ok_or_else(invalid)?;
        for ty in 0..tile_h {
            for tx in 0..tile_w {
                let dest_pixel = (h as usize - 1 - (y0 + ty)) * w as usize + x0 + tx;
                if std::mem::replace(&mut covered[dest_pixel], true) {
                    return Err(invalid());
                }
                let src = (ty * tile_w + tx) * bpp;
                let dst = dest_pixel * bpp;
                if rgba16 {
                    for channel in 0..4 {
                        pixels[dst + channel * 2..dst + channel * 2 + 2].copy_from_slice(
                            &tile[src + (3 - channel) * 2..src + (3 - channel) * 2 + 2],
                        );
                    }
                } else {
                    pixels[dst..dst + 3].copy_from_slice(&[
                        tile[src + 2],
                        tile[src + 1],
                        tile[src],
                    ]);
                }
            }
        }
        // FOR4 chunks are padded to a four-byte boundary; accept the historic
        // unpadded final tile as well, but no unexamined bytes.
        let padding = (4 - exact % 4) % 4;
        let padded_end = end.checked_add(padding).ok_or_else(invalid)?;
        pos = if end == data.len() {
            end
        } else {
            if data
                .get(end..padded_end)
                .ok_or_else(invalid)?
                .iter()
                .any(|b| *b != 0)
            {
                return Err(invalid());
            }
            padded_end
        };
    }
    if pos != data.len() || covered.iter().any(|value| !value) {
        return Err(invalid());
    }
    Ok((w, h, pixels))
}

/// Uncompressed 16-bit RGBA tiles; alpha association requires separate policy.
pub fn decode_rgba16(data: &[u8]) -> io::Result<Rgba16Image> {
    let (width, height, rgba_be) = decode_tiles(data, true)?;
    Ok(Rgba16Image {
        width,
        height,
        rgba_be,
    })
}

/// Uncompressed RGB8 tiles returned in top-to-bottom order.
pub fn decode(data: &[u8]) -> io::Result<RgbImage> {
    let (width, height, rgb) = decode_tiles(data, false)?;
    Ok(RgbImage { width, height, rgb })
}
/// Compare independently decoded samples to a top-down 8-bit RGB reference.
pub fn verify(data: &[u8], width: u32, height: u32, rgb: &[u8]) -> io::Result<()> {
    let image = decode(data)?;
    if image.width != width || image.height != height || image.rgb != rgb {
        return Err(invalid());
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn real_multitile_rgba16_preserves_samples_and_alpha() {
        use std::{fs, path::Path, sync::atomic::AtomicBool, time::Duration};
        let root =
            std::env::temp_dir().join(format!("jxl-iff-rgba-tiles-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let png = root.join("input.png");
        let iff = root.join("source.iff");
        let mut samples = Vec::new();
        for y in 0..130u16 {
            for x in 0..130u16 {
                for value in [x * 251, y * 251, x ^ (y << 7), 65535 - x * 257] {
                    samples.extend_from_slice(&value.to_be_bytes());
                }
            }
        }
        let mut writer = png::Encoder::new(fs::File::create(&png).unwrap(), 130, 130);
        writer.set_color(png::ColorType::Rgba);
        writer.set_depth(png::BitDepth::Sixteen);
        writer
            .write_header()
            .unwrap()
            .write_image_data(&samples)
            .unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &bin.join("oiiotool.exe"),
            &[
                "--no-autopremult".into(),
                png.as_os_str().into(),
                "-d".into(),
                "uint16".into(),
                "--compression".into(),
                "none".into(),
                "-o".into(),
                iff.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let before = fs::read(&iff).unwrap();
        assert!(be16(&before[38..40]) > 1);
        assert_eq!(decode_rgba16(&before).unwrap().rgba_be, samples);
        let stage = crate::iff_rgba16_conversion::convert(
            &iff,
            &root,
            crate::iff_rgba16_conversion::Tools {
                encoder: &bin.join("cjxl.exe"),
                decoder: &bin.join("djxl.exe"),
                inspector: &bin.join("jxlinfo.exe"),
            },
            crate::iff_inspection::IffColor::Srgb,
            crate::iff_safe_preview::AlphaAssociation::Straight,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        drop(stage);
        assert_eq!(fs::read(&iff).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn real_multitile_rgb_is_exact_and_converts_without_touching_source() {
        use std::{fs, path::Path, sync::atomic::AtomicBool, time::Duration};
        let root = std::env::temp_dir().join(format!("jxl-iff-tiles-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let ppm = root.join("source.ppm");
        let iff = root.join("source.iff");
        let mut samples = Vec::new();
        for y in 0..129u32 {
            for x in 0..129u32 {
                samples.extend_from_slice(&[x as u8, y as u8, (x ^ y) as u8]);
            }
        }
        let mut input = b"P6\n129 129\n255\n".to_vec();
        input.extend_from_slice(&samples);
        fs::write(&ppm, input).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &bin.join("oiiotool.exe"),
            &[
                ppm.as_os_str().into(),
                "-d".into(),
                "uint8".into(),
                "--compression".into(),
                "none".into(),
                "-o".into(),
                iff.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let bytes = fs::read(&iff).unwrap();
        assert!(be16(&bytes[38..40]) > 1);
        assert_eq!(decode(&bytes).unwrap().rgb, samples);
        let mut overlap = bytes.clone();
        let second = 64 + 8 + be32(&bytes[68..72]) as usize;
        overlap[second + 8..second + 16].copy_from_slice(&bytes[72..80]);
        assert!(decode(&overlap).is_err());
        let mut hole = bytes.clone();
        let mut last = 64usize;
        for _ in 1..be16(&bytes[38..40]) {
            let chunk = be32(&bytes[last + 4..last + 8]) as usize;
            last += 8 + chunk + (4 - chunk % 4) % 4;
        }
        hole.truncate(last);
        hole[38..40].copy_from_slice(&(be16(&bytes[38..40]) - 1).to_be_bytes());
        let outer_size = (hole.len() - 8) as u32;
        let bitmap_size = (hole.len() - 60) as u32;
        hole[4..8].copy_from_slice(&outer_size.to_be_bytes());
        hole[56..60].copy_from_slice(&bitmap_size.to_be_bytes());
        assert!(decode(&hole).is_err());
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
        let destination = root.join("converted.jxl");
        crate::iff_rgb_executor::convert(
            &iff,
            &destination,
            &root,
            &root.join("journal"),
            crate::iff_rgb_executor::Tools {
                encoder: &bin.join("cjxl.exe"),
                decoder: &bin.join("djxl.exe"),
                inspector: &bin.join("jxlinfo.exe"),
            },
            crate::iff_inspection::IffColor::Srgb,
            &crate::resource_estimate::ResourceBudget::default(),
            crate::resource_monitor::ResourceReserves::new(64, 128).unwrap(),
            Duration::from_secs(30),
            &cancel,
        )
        .unwrap();
        assert!(destination.is_file());
        assert_eq!(fs::read(&iff).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn real_asymmetric_rgba16_is_exact_and_ambiguous_layouts_fail_closed() {
        use std::{fs, path::Path, sync::atomic::AtomicBool, time::Duration};
        let root = std::env::temp_dir().join(format!("jxl-iff16-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let png_path = root.join("input.png");
        let iff_path = root.join("image.iff");
        let values: [u16; 16] = [
            0x1234, 0x3456, 0x789a, 0xcdef, 0x0123, 0x4567, 0x89ab, 0xfedc, 0x1357, 0x2468, 0x369a,
            0xeeee, 0xaaaa, 0x5555, 0x7777, 0xbbbb,
        ];
        let samples: Vec<u8> = values.into_iter().flat_map(u16::to_be_bytes).collect();
        {
            let mut encoder = png::Encoder::new(fs::File::create(&png_path).unwrap(), 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Sixteen);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&samples)
                .unwrap();
        }
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/oiiotool.exe");
        crate::process_runner::run_tool(
            &tool,
            &[
                "--no-autopremult".into(),
                png_path.as_os_str().into(),
                "-d".into(),
                "uint16".into(),
                "--compression".into(),
                "none".into(),
                "-o".into(),
                iff_path.as_os_str().into(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let bytes = fs::read(&iff_path).unwrap();
        let image = decode_rgba16(&bytes).unwrap();
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(image.rgba_be, samples);
        for (offset, value) in [(35usize, 7u8), (37, 0), (39, 2), (43, 1), (75, 1), (79, 0)] {
            let mut altered = bytes.clone();
            altered[offset] = value;
            assert!(decode_rgba16(&altered).is_err(), "mutation at {offset}");
        }
        assert!(decode_rgba16(&bytes[..bytes.len() - 1]).is_err());
        let mut extra = bytes.clone();
        extra.extend_from_slice(b"HIST");
        assert!(decode_rgba16(&extra).is_err());
        assert!(decode(&bytes).is_err());
        assert_eq!(fs::read(&iff_path).unwrap(), bytes);
        fs::remove_file(png_path).unwrap();
        fs::remove_file(iff_path).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn real_oiio_fixture_is_decoded_and_mutations_rejected() {
        use std::{fs, sync::atomic::AtomicBool, time::Duration};
        let tool = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/oiiotool.exe");
        if !tool.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("iff-narrow-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let ppm = root.join("source.ppm");
        let iff = root.join("fixture.iff");
        let rgb = [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
        let mut input = b"P6\n2 2\n255\n".to_vec();
        input.extend(rgb);
        fs::write(&ppm, input).unwrap();
        crate::process_runner::run_tool(
            &tool,
            &[
                ppm.as_os_str().into(),
                "-d".into(),
                "uint8".into(),
                "--compression".into(),
                "none".into(),
                "-o".into(),
                iff.as_os_str().into(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let data = fs::read(&iff).unwrap();
        let decoded = decode(&data).unwrap();
        verify(&data, 2, 2, &rgb).unwrap();
        assert_eq!(
            decoded,
            RgbImage {
                width: 2,
                height: 2,
                rgb: rgb.to_vec()
            }
        );
        for offset in [0, 7, 15, 35, 37, 39, 43, 51, 59, 63, 67, 71, 73, 75, 77, 79] {
            let mut bad = data.clone();
            bad[offset] ^= 0xff;
            assert!(decode(&bad).is_err(), "offset {offset}");
        }
        assert!(decode(&data[..data.len() - 1]).is_err());
        let mut changed = data.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert_ne!(decode(&changed).unwrap().rgb, rgb);
        assert!(verify(&changed, 2, 2, &rgb).is_err());
        assert!(verify(&data, 1, 4, &rgb).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
