//! Narrow independent Maya IFF RGB sample reader. No IPC or publication authority.
//! Supported: one full-image, uncompressed 8-bit RGB tile in a strict FOR4/CIMG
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

/// Narrow single-tile, uncompressed 16-bit RGBA IFF. All other chunks,
/// metadata, compression, depth channels and multi-tile layouts fail closed.
/// Autodesk specifies RGBA tiles with four 16-bit coordinates; OpenImageIO's
/// IFF reader reverses channel order, reads 16-bit big-endian and flips rows:
/// https://download.autodesk.com/us/Maya/2009help/files/Maya_Image_File_Format__IFF_Introduction_to_the_image_library.htm
/// https://raw.githubusercontent.com/AcademySoftwareFoundation/OpenImageIO/main/src/iff.imageio/iffinput.cpp
pub fn decode_rgba16(data: &[u8]) -> io::Result<Rgba16Image> {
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
    if w == 0
        || h == 0
        || w > 65536
        || h > 65536
        || be16(&data[28..30]) != 1
        || be16(&data[30..32]) != 1
        || be32(&data[32..36]) != 3
        || be16(&data[36..38]) != 1
        || be16(&data[38..40]) != 1
        || be32(&data[40..44]) != 0
        || data[44..52] != [0; 8]
    {
        return Err(invalid());
    }
    if &data[52..56] != b"FOR4"
        || &data[60..64] != b"TBMP"
        || be32(&data[56..60]) as usize != data.len() - 60
        || &data[64..68] != b"RGBA"
    {
        return Err(invalid());
    }
    let count = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(8))
        .filter(|n| *n <= LIMIT)
        .ok_or_else(invalid)?;
    if be32(&data[68..72]) as usize != count.checked_add(8).ok_or_else(invalid)?
        || data.len() != 80usize.checked_add(count).ok_or_else(invalid)?
        || be16(&data[72..74]) != 0
        || be16(&data[74..76]) != 0
        || u32::from(be16(&data[76..78])) != w - 1
        || u32::from(be16(&data[78..80])) != h - 1
    {
        return Err(invalid());
    }
    let stride = w as usize * 8;
    let mut rgba_be = vec![0u8; count];
    for y in 0..h as usize {
        let src = 80 + (h as usize - 1 - y) * stride;
        let dst = y * stride;
        for x in 0..w as usize {
            let i = src + x * 8;
            let o = dst + x * 8;
            rgba_be[o..o + 8].copy_from_slice(&[
                data[i + 6],
                data[i + 7],
                data[i + 4],
                data[i + 5],
                data[i + 2],
                data[i + 3],
                data[i],
                data[i + 1],
            ]);
        }
    }
    Ok(Rgba16Image {
        width: w,
        height: h,
        rgba_be,
    })
}
/// Reads a bounded byte slice. RGB samples are returned in top-to-bottom order.
pub fn decode(data: &[u8]) -> io::Result<RgbImage> {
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
    if w == 0
        || h == 0
        || w > 65536
        || h > 65536
        || be16(&data[28..30]) != 1
        || be16(&data[30..32]) != 1
        || be32(&data[32..36]) != 1
        || be16(&data[36..38]) != 0
        || be16(&data[38..40]) != 1
        || be32(&data[40..44]) != 0
        || data[44..52] != [0; 8]
    {
        return Err(invalid());
    }
    if &data[52..56] != b"FOR4"
        || &data[60..64] != b"TBMP"
        || be32(&data[56..60]) as usize != data.len() - 60
        || &data[64..68] != b"RGBA"
    {
        return Err(invalid());
    }
    let n = (w as usize)
        .checked_mul(h as usize)
        .and_then(|v| v.checked_mul(3))
        .filter(|v| *v <= LIMIT)
        .ok_or_else(invalid)?;
    let chunk = be32(&data[68..72]) as usize;
    if chunk != n.checked_add(8).ok_or_else(invalid)?
        || data.len() != 80usize.checked_add(n).ok_or_else(invalid)?
        || be16(&data[72..74]) != 0
        || be16(&data[74..76]) != 0
        || u32::from(be16(&data[76..78])) != w - 1
        || u32::from(be16(&data[78..80])) != h - 1
    {
        return Err(invalid());
    }
    let row = (w as usize) * 3;
    let mut rgb = vec![0; n];
    for y in 0..h as usize {
        let source = 80 + (h as usize - 1 - y) * row;
        let dest = y * row;
        for x in 0..w as usize {
            let i = source + x * 3;
            let o = dest + x * 3;
            rgb[o..o + 3].copy_from_slice(&[data[i + 2], data[i + 1], data[i]]);
        }
    }
    Ok(RgbImage {
        width: w,
        height: h,
        rgb,
    })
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
