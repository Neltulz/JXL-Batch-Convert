//! Isolated, bounded TIFF sample decoder. No source mutations or IPC.
//! Only simple unprofiled single-page classic TIFF RGB with an explicit sRGB
//! assumption; unassociated alpha is supported. Parent enforces a process cap.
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
const MAX_PIXELS: usize = 16 * 1024 * 1024;
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Unsupported or invalid TIFF")
}
fn validate_ifd(data: &[u8]) -> io::Result<()> {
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
    for i in 0..count {
        let p = first + i * 12;
        let tag = u16at(p)?;
        let ty = u16at(p + 2)?;
        let n = u32at(p + 4)? as usize;
        if !matches!(
            tag,
            256 | 257
                | 258
                | 259
                | 262
                | 273
                | 274
                | 277
                | 278
                | 279
                | 282
                | 283
                | 284
                | 296
                | 317
                | 338
                | 339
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
            .filter(|x| *x <= 1024 * 1024)
            .ok_or_else(invalid)?;
        if size > 4 {
            let off = u32at(p + 8)? as usize;
            if off < 8 || off.checked_add(size).filter(|x| *x <= data.len()).is_none() {
                return Err(invalid());
            }
        }
    }
    Ok(())
}
fn decode(data: &[u8]) -> io::Result<(u32, u32, u8, bool, Vec<u8>)> {
    validate_ifd(data)?;
    let mut limits = Limits::default();
    limits.decoding_buffer_size = MAX_PIXELS;
    limits.ifd_value_size = 1024 * 1024;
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
    let (depth, alpha) = match decoder.colortype().map_err(|_| invalid())? {
        ColorType::RGB(8) => (8, false),
        ColorType::RGBA(8) => (8, true),
        ColorType::RGB(16) => (16, false),
        ColorType::RGBA(16) => (16, true),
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
    let bytes = match decoder.read_image().map_err(|_| invalid())? {
        DecodingResult::U8(v) if depth == 8 => v,
        DecodingResult::U16(v) if depth == 16 => v.into_iter().flat_map(u16::to_be_bytes).collect(),
        _ => return Err(invalid()),
    };
    if bytes.len() != size {
        return Err(invalid());
    }
    Ok((width, height, depth, alpha, bytes))
}
fn run() -> io::Result<()> {
    let args: Vec<_> = env::args_os().collect();
    if args.len() != 3 || args[2] != "--assume-srgb" || !Path::new(&args[1]).is_absolute() {
        return Err(invalid());
    }
    let file = File::open(&args[1])?;
    if file.metadata()?.len() > MAX_FILE {
        return Err(invalid());
    }
    let mut data = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_FILE {
        return Err(invalid());
    }
    let (width, height, depth, alpha, pixels) = decode(&data)?;
    io::stdout().lock().write_all(&pixels)?;
    eprintln!("{{\"width\":{width},\"height\":{height},\"depth\":{depth},\"alpha\":{alpha}}}");
    Ok(())
}
fn main() {
    if run().is_err() {
        eprintln!("Unsupported or invalid TIFF");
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
                let bytes = fixture(depth, alpha, None, false, false);
                let (w, h, d, a, pixels) = decode(&bytes).unwrap();
                assert_eq!((w, h, d, a), (2, 1, depth, alpha.is_some()));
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
                assert_eq!(pixels, expected);
            }
        }
    }
    #[test]
    fn rejects_associated_alpha_orientation_profiles_pages_and_corruption() {
        assert!(decode(&fixture(
            8,
            Some(ExtraSamples::AssociatedAlpha),
            None,
            false,
            false
        ))
        .is_err());
        assert!(decode(&fixture(8, None, Some(6), false, false)).is_err());
        assert!(decode(&fixture(8, None, None, true, false)).is_err());
        assert!(decode(&fixture(8, None, None, false, true)).is_err());
        let mut invalid = fixture(8, None, None, false, false);
        invalid.truncate(invalid.len() / 2);
        assert!(decode(&invalid).is_err());
    }
}
