//! Isolated, bounded TIFF sample decoder. No source mutations or IPC.
//! Single-page classic TIFF RGB with unassociated alpha and optional RGB ICC.
//! The parent enforces a process cap and verifies the output independently.
use std::{
    collections::HashSet,
    env,
    fs::File,
    io::{self, Cursor, Read, Write},
    path::Path,
};
use tiff::{
    decoder::{Decoder, DecodingResult, Limits},
    tags::Tag,
    ColorType,
};
const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_PIXELS: usize = 128 * 1024 * 1024;
const MAX_TAG_BYTES: usize = 1024 * 1024;

#[derive(Default)]
struct Tags<'a> {
    icc: Option<&'a [u8]>,
    ancillary: bool,
}

struct Image<'a> {
    width: u32,
    height: u32,
    depth: u8,
    alpha: bool,
    ycbcr: bool,
    pixels: Vec<u8>,
    tags: Tags<'a>,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Unsupported or invalid TIFF")
}
fn validate_ifd(data: &[u8]) -> io::Result<Tags<'_>> {
    if data.len() < 8 {
        return Err(invalid());
    }
    let le = match &data[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Err(invalid()),
    };
    let u16at = |n: usize| -> io::Result<u16> {
        let b: [u8; 2] = data
            .get(n..n.checked_add(2).ok_or_else(invalid)?)
            .ok_or_else(invalid)?
            .try_into()
            .map_err(|_| invalid())?;
        Ok(if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let u32at = |n: usize| -> io::Result<u32> {
        let b: [u8; 4] = data
            .get(n..n.checked_add(4).ok_or_else(invalid)?)
            .ok_or_else(invalid)?
            .try_into()
            .map_err(|_| invalid())?;
        Ok(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    if u16at(2)? != 42 {
        return Err(invalid());
    }
    let start = u32at(4)? as usize;
    if start < 8 {
        return Err(invalid());
    }
    let count = u16at(start)? as usize;
    if count == 0 || count > 256 {
        return Err(invalid());
    }
    let first = start.checked_add(2).ok_or_else(invalid)?;
    let next = first
        .checked_add(count.checked_mul(12).ok_or_else(invalid)?)
        .ok_or_else(invalid)?;
    if u32at(next)? != 0 {
        return Err(invalid());
    }
    let mut seen = HashSet::new();
    let mut tags = Tags::default();
    let mut has_non_srgb_chromaticities = false;
    let mut jpeg = false;
    let mut ycbcr = false;
    for i in 0..count {
        let p = first + i * 12;
        let tag = u16at(p)?;
        let ty = u16at(p + 2)?;
        let n = u32at(p + 4)? as usize;
        if !matches!(
            tag,
            254 | 255
                | 256
                | 257
                | 258
                | 259
                | 262
                | 266
                | 273
                | 274
                | 277
                | 278
                | 279
                | 282
                | 283
                | 284
                | 296
                | 297
                | 317
                | 318
                | 319
                | 338
                | 339
                | 270..=272 | 285 | 305 | 306 | 315 | 316 | 347 | 530 | 531 | 532 | 700
                | 33432 | 33723 | 34377 | 34665 | 34675
        ) || !seen.insert(tag)
        {
            return Err(invalid());
        }
        let unit = match ty {
            1 | 2 | 6 | 7 => 1usize,
            3 | 8 => 2,
            4 | 9 | 11 => 4,
            5 | 10 | 12 => 8,
            _ => return Err(invalid()),
        };
        let size = n
            .checked_mul(unit)
            .filter(|x| (1..=MAX_TAG_BYTES).contains(x))
            .ok_or_else(invalid)?;
        let value_at = if size > 4 {
            let value_at = u32at(p + 8)? as usize;
            if value_at < 8 {
                return Err(invalid());
            }
            value_at
        } else {
            p + 8
        };
        let value = data
            .get(value_at..value_at.checked_add(size).ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        match tag {
            259 if ty == 3 && n == 1 && u16at(value_at)? == 7 => jpeg = true,
            259 if ty == 3 && n == 1 && u16at(value_at)? == 6 => return Err(invalid()),
            262 if ty == 3 && n == 1 && u16at(value_at)? == 6 => ycbcr = true,
            347 if ty == 7 && size >= 4 => (),
            // Conversion below is defined only for full-resolution chroma and
            // the TIFF default YCbCr coefficients and reference range.
            530 if ty == 3 && n == 2 && u16at(value_at)? == 1 && u16at(value_at + 2)? == 1 => (),
            531 if ty == 3 && n == 1 && matches!(u16at(value_at)?, 1 | 2) => (),
            532 if ty == 5 && n == 6 => {
                for (i, expected) in [0u32, 255, 128, 255, 128, 255].into_iter().enumerate() {
                    let num = u32at(value_at + i * 8)?;
                    let den = u32at(value_at + i * 8 + 4)?;
                    if den == 0 || u64::from(num) != u64::from(expected) * u64::from(den) { return Err(invalid()); }
                }
            }
            347 | 530 | 531 | 532 => return Err(invalid()),
            // Full-resolution primary image only. SubIFDs and any second IFD
            // are rejected separately.
            254 if ty != 4 || n != 1 || u32at(value_at)? != 0 => return Err(invalid()),
            255 if ty != 3 || n != 1 || u16at(value_at)? != 1 => return Err(invalid()),
            266 if ty != 3 || n != 1 || u16at(value_at)? != 1 => return Err(invalid()),
            297 if ty != 3 || n != 2 || u16at(value_at)? != 0 || u16at(value_at + 2)? != 1 => {
                return Err(invalid());
            }
            318 | 319 => {
                let standard: &[f64] = if tag == 318 {
                    &[0.3127, 0.3290]
                } else {
                    &[0.64, 0.33, 0.30, 0.60, 0.15, 0.06]
                };
                if ty != 5 || n != standard.len() {
                    return Err(invalid());
                }
                for (i, expected) in standard.iter().enumerate() {
                    let numerator = u32at(value_at + i * 8)?;
                    let denominator = u32at(value_at + i * 8 + 4)?;
                    if denominator == 0 || numerator > denominator {
                        return Err(invalid());
                    }
                    has_non_srgb_chromaticities |=
                        (f64::from(numerator) / f64::from(denominator) - expected).abs() > 0.0001;
                }
            }
            270..=272 | 285 | 305 | 306 | 315 | 316 | 33432 if ty == 2 => tags.ancillary = true,
            700 if matches!(ty, 1 | 7) => tags.ancillary = true,
            33723 | 34377 if matches!(ty, 1 | 7) => tags.ancillary = true,
            34665 if ty == 4 && n == 1 => {
                let offset = u32at(value_at)? as usize;
                if offset < 8 { return Err(invalid()); }
                let count = u16at(offset)? as usize;
                if count > 256 || offset.checked_add(2 + count * 12 + 4)
                    .is_none_or(|end| end > data.len()) { return Err(invalid()); }
                tags.ancillary = true;
            }
            33723 | 34377 | 34665 => return Err(invalid()),
            270..=272 | 285 | 305 | 306 | 315 | 316 | 33432 | 700 => return Err(invalid()),
            34675 if matches!(ty, 1 | 7) && size >= 132 => tags.icc = Some(value),
            34675 => return Err(invalid()),
            _ => (),
        }
    }
    if jpeg != ycbcr || (ycbcr && !seen.contains(&530)) { return Err(invalid()); }
    if tags.icc.is_none() && has_non_srgb_chromaticities {
        return Err(invalid());
    }
    Ok(tags)
}
fn decode(data: &[u8], assume_srgb: bool) -> io::Result<Image<'_>> {
    let tags = validate_ifd(data)?;
    if tags.icc.is_none() && !assume_srgb {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "TIFF without an ICC profile requires the sRGB assumption",
        ));
    }
    let mut limits = Limits::default();
    limits.decoding_buffer_size = MAX_PIXELS;
    limits.ifd_value_size = MAX_TAG_BYTES;
    limits.intermediate_buffer_size = 64 * 1024 * 1024;
    let mut decoder = Decoder::new(Cursor::new(data))
        .map_err(|_| invalid())?
        .with_limits(limits);
    if decoder.more_images() {
        return Err(invalid());
    }
    if decoder
        .find_tag_unsigned::<u16>(Tag::Orientation)
        .map_err(|_| invalid())?
        .unwrap_or(1)
        != 1
        || decoder
            .find_tag_unsigned::<u16>(Tag::PlanarConfiguration)
            .map_err(|_| invalid())?
            .unwrap_or(1)
            != 1
    {
        return Err(invalid());
    }
    let (width, height) = decoder.dimensions().map_err(|_| invalid())?;
    let color = decoder.colortype().map_err(|_| invalid())?;
    let ycbcr = matches!(color, ColorType::YCbCr(8));
    let (depth, alpha) = match color {
        ColorType::RGB(8) => (8, false),
        ColorType::RGBA(8) => (8, true),
        ColorType::RGB(16) => (16, false),
        ColorType::RGBA(16) => (16, true),
        ColorType::YCbCr(8) => (8, false),
        _ => return Err(invalid()),
    };
    let samples = decoder
        .find_tag_unsigned::<u16>(Tag::SamplesPerPixel)
        .map_err(|_| invalid())?
        .unwrap_or(1);
    let extra = decoder
        .find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)
        .map_err(|_| invalid())?;
    if (alpha && (samples != 4 || extra.as_deref() != Some(&[2][..])))
        || (!alpha && (samples != 3 || extra.is_some()))
    {
        return Err(invalid());
    }
    if let Some(values) = decoder
        .find_tag_unsigned_vec::<u16>(Tag::SampleFormat)
        .map_err(|_| invalid())?
    {
        if values.len() != samples as usize || values.iter().any(|v| *v != 1) {
            return Err(invalid());
        }
    }
    let size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(samples as usize))
        .and_then(|v| v.checked_mul((depth / 8) as usize))
        .filter(|v| *v > 0 && *v <= MAX_PIXELS)
        .ok_or_else(invalid)?;
    if width > 8192 || height > 8192 {
        return Err(invalid());
    }
    let mut bytes = match decoder.read_image().map_err(|_| invalid())? {
        DecodingResult::U8(v) if depth == 8 => v,
        DecodingResult::U16(v) if depth == 16 => v.into_iter().flat_map(u16::to_be_bytes).collect(),
        _ => return Err(invalid()),
    };
    if bytes.len() != size {
        return Err(invalid());
    }
    if ycbcr {
        for pixel in bytes.chunks_exact_mut(3) {
            let y = f64::from(pixel[0]);
            let cb = f64::from(pixel[1]) - 128.0;
            let cr = f64::from(pixel[2]) - 128.0;
            pixel[0] = (y + 1.402 * cr).round().clamp(0.0, 255.0) as u8;
            pixel[1] = (y - 0.344136 * cb - 0.714136 * cr).round().clamp(0.0, 255.0) as u8;
            pixel[2] = (y + 1.772 * cb).round().clamp(0.0, 255.0) as u8;
        }
    }
    Ok(Image {
        width,
        height,
        depth,
        alpha,
        ycbcr,
        pixels: bytes,
        tags,
    })
}
fn run() -> io::Result<()> {
    let args: Vec<_> = env::args_os().collect();
    if args.len() != 3 || !Path::new(&args[1]).is_absolute() {
        return Err(invalid());
    }
    let assume_srgb = if args[2] == "--assume-srgb" {
        true
    } else if args[2] == "--require-icc" {
        false
    } else {
        return Err(invalid());
    };
    let file = File::open(&args[1])?;
    if file.metadata()?.len() > MAX_FILE {
        return Err(invalid());
    }
    let mut data = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_FILE {
        return Err(invalid());
    }
    let Image {
        width,
        height,
        depth,
        alpha,
        ycbcr,
        pixels,
        tags,
    } = decode(&data, assume_srgb)?;
    let mut stdout = io::stdout().lock();
    stdout.write_all(&pixels)?;
    let profile = tags.icc.unwrap_or_default();
    stdout.write_all(profile)?;
    let (profile_bytes, ancillary) = (profile.len(), tags.ancillary);
    eprintln!("{{\"width\":{width},\"height\":{height},\"depth\":{depth},\"alpha\":{alpha},\"ycbcr\":{ycbcr},\"profile_bytes\":{profile_bytes},\"ancillary\":{ancillary}}}");
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        if error.kind() == io::ErrorKind::InvalidInput {
            eprintln!("TIFF without an ICC profile requires the sRGB assumption");
        } else if error.kind() == io::ErrorKind::Unsupported {
            eprintln!("{error}");
        } else {
            eprintln!("Unsupported or invalid TIFF");
        }
        std::process::exit(1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use tiff::{
        encoder::{colortype, TiffEncoder},
        tags::{ExtraSamples, Tag},
    };
    fn fixture(
        depth: u8,
        alpha: Option<ExtraSamples>,
        orientation: Option<u16>,
        profile: bool,
        pages: bool,
        ancillary: bool,
    ) -> Vec<u8> {
        let mut data = Vec::new();
        {
            let mut enc = TiffEncoder::new(Cursor::new(&mut data)).unwrap();
            if depth == 8 {
                let mut image = enc.new_image::<colortype::RGB8>(2, 1).unwrap();
                if let Some(a) = alpha {
                    image.extra_samples(&[a]).unwrap();
                }
                if let Some(v) = orientation {
                    image.encoder().write_tag(Tag::Orientation, v).unwrap();
                }
                if profile {
                    image
                        .encoder()
                        .write_tag(Tag::IccProfile, &[1u8, 2, 3][..])
                        .unwrap();
                }
                if ancillary {
                    image
                        .encoder()
                        .write_tag(Tag::Software, "TIFF fixture")
                        .unwrap();
                }
                let pixels: Vec<u8> = if alpha.is_some() {
                    vec![10, 20, 30, 40, 50, 60, 70, 80]
                } else {
                    vec![10, 20, 30, 50, 60, 70]
                };
                image.write_data(&pixels).unwrap();
            } else {
                let mut image = enc.new_image::<colortype::RGB16>(2, 1).unwrap();
                if let Some(a) = alpha {
                    image.extra_samples(&[a]).unwrap();
                }
                let pixels: Vec<u16> = if alpha.is_some() {
                    vec![1, 257, 12345, 65535, 5, 321, 2222, 4444]
                } else {
                    vec![1, 257, 12345, 5, 321, 2222]
                };
                image.write_data(&pixels).unwrap();
            }
            if pages {
                enc.new_image::<colortype::RGB8>(1, 1)
                    .unwrap()
                    .write_data(&[1, 2, 3])
                    .unwrap();
            }
        }
        data
    }
    #[test]
    fn decodes_exact_rgb_and_straight_rgba_samples_in_both_depths() {
        for depth in [8, 16] {
            for alpha in [None, Some(ExtraSamples::UnassociatedAlpha)] {
                let bytes = fixture(depth, alpha, None, false, false, false);
                let image = decode(&bytes, true).unwrap();
                assert_eq!(
                    (image.width, image.height, image.depth, image.alpha),
                    (2, 1, depth, alpha.is_some())
                );
                let expected = if depth == 8 {
                    if alpha.is_some() {
                        vec![10, 20, 30, 40, 50, 60, 70, 80]
                    } else {
                        vec![10, 20, 30, 50, 60, 70]
                    }
                } else {
                    let words: Vec<u16> = if alpha.is_some() {
                        vec![1, 257, 12345, 65535, 5, 321, 2222, 4444]
                    } else {
                        vec![1, 257, 12345, 5, 321, 2222]
                    };
                    words.into_iter().flat_map(u16::to_be_bytes).collect()
                };
                assert_eq!(image.pixels, expected);
            }
        }
    }
    #[test]
    fn accepts_descriptive_metadata_and_requires_color_evidence() {
        let data = fixture(8, None, None, false, false, true);
        assert!(decode(&data, true).unwrap().tags.ancillary);
        assert!(decode(&data, false).is_err());
    }
    #[test]
    fn rejects_obsolete_jpeg_compression() {
        let mut data = fixture(8, None, None, false, false, false);
        let le = &data[..2] == b"II";
        let read_u32 = |bytes: [u8; 4]| if le { u32::from_le_bytes(bytes) } else { u32::from_be_bytes(bytes) };
        let read_u16 = |bytes: [u8; 2]| if le { u16::from_le_bytes(bytes) } else { u16::from_be_bytes(bytes) };
        let ifd = read_u32(data[4..8].try_into().unwrap()) as usize;
        let count = read_u16(data[ifd..ifd + 2].try_into().unwrap()) as usize;
        let tag = (0..count).map(|i| ifd + 2 + i * 12)
            .find(|&p| read_u16(data[p..p + 2].try_into().unwrap()) == 259).unwrap();
        let jpeg = if le { 6u16.to_le_bytes() } else { 6u16.to_be_bytes() };
        data[tag + 8..tag + 10].copy_from_slice(&jpeg);
        let error = match validate_ifd(&data) { Ok(_) => panic!("JPEG compression was accepted"), Err(e) => e };
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
    #[test]
    fn decodes_jpeg_ycbcr_with_independent_rgb_reference() {
        let magick = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("bin/imagemagick/magick.exe");
        if !magick.is_file() { return; }
        let root = std::env::temp_dir().join(format!("tiff-jpeg-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("jpeg.tif");
        let status = std::process::Command::new(&magick).args(["-size", "32x24", "gradient:red-blue", "-colorspace", "YCbCr", "-sampling-factor", "1x1", "-compress", "jpeg"]).arg(&source).status().unwrap();
        assert!(status.success());
        let input = std::fs::read(&source).unwrap();
        let image = decode(&input, true).unwrap();
        let expected = std::process::Command::new(&magick).arg(&source).args(["-depth", "8", "RGB:-"]).output().unwrap();
        assert!(expected.status.success());
        assert_eq!(image.pixels.len(), expected.stdout.len());
        assert!(image.pixels.iter().zip(&expected.stdout).all(|(a, b)| a.abs_diff(*b) <= 3));
        assert_eq!(std::fs::read(&source).unwrap(), input);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_associated_alpha_orientation_invalid_profiles_pages_and_corruption() {
        assert!(decode(
            &fixture(
                8,
                Some(ExtraSamples::AssociatedAlpha),
                None,
                false,
                false,
                false,
            ),
            true
        )
        .is_err());
        assert!(decode(&fixture(8, None, Some(6), false, false, false), true).is_err());
        assert!(decode(&fixture(8, None, None, true, false, false), true).is_err());
        assert!(decode(&fixture(8, None, None, false, true, true), true).is_err());
        let mut invalid = fixture(8, None, None, false, false, false);
        invalid.truncate(invalid.len() / 2);
        assert!(decode(&invalid, true).is_err());
    }
}
