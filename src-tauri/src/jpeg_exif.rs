//! Bounded EXIF IFD0 orientation evidence; not color-profile authorization.
//! Rejects ambiguous orientation and chained IFDs; comparisons cover every byte.
use std::io;

#[derive(Debug, PartialEq, Eq)]
pub struct ExifOrientation {
    pub orientation: u8,
    normalized_tiff: Vec<u8>,
    orientation_only: bool,
}
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Unsupported or ambiguous EXIF metadata",
    )
}
pub fn inspect(app1: &[u8]) -> io::Result<ExifOrientation> {
    inspect_inner(app1, Policy::Strict)
}

/// Allow additional EXIF directories only when the caller retains the source
/// and verifies the complete EXIF payload on the converted output.
pub(crate) fn inspect_with_retained_source(app1: &[u8]) -> io::Result<ExifOrientation> {
    inspect_inner(app1, Policy::RetainedJpeg)
}

#[derive(Clone, Copy, PartialEq)]
enum Policy {
    Strict,
    RetainedJpeg,
    RetainedPng,
}

/// PNG writers sometimes use a LONG zero for unspecified orientation.
/// Only accept it when retaining the original and discarding this EXIF.
pub(crate) fn png_is_upright(tiff: &[u8]) -> bool {
    if tiff.len() > 65527 {
        return false;
    }
    let app1 = [b"Exif\0\0".as_slice(), tiff].concat();
    inspect_inner(&app1, Policy::RetainedPng).is_ok_and(|v| v.orientation == 1)
}

fn inspect_inner(app1: &[u8], policy: Policy) -> io::Result<ExifOrientation> {
    if app1.len() > 65533 || !app1.starts_with(b"Exif\0\0") {
        return Err(invalid());
    }
    let t = &app1[6..];
    let little = match t.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return Err(invalid()),
    };
    let read16 = |pos: usize| -> io::Result<u16> {
        let b: [u8; 2] = t
            .get(pos..pos.checked_add(2).ok_or_else(invalid)?)
            .ok_or_else(invalid)?
            .try_into()
            .map_err(|_| invalid())?;
        Ok(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let read32 = |pos: usize| -> io::Result<u32> {
        let b: [u8; 4] = t
            .get(pos..pos.checked_add(4).ok_or_else(invalid)?)
            .ok_or_else(invalid)?
            .try_into()
            .map_err(|_| invalid())?;
        Ok(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    if read16(2)? != 42 {
        return Err(invalid());
    }
    let start = usize::try_from(read32(4)?).map_err(|_| invalid())?;
    if start < 8 {
        return Err(invalid());
    }
    let count = usize::from(read16(start)?);
    if count > 256 {
        return Err(invalid());
    }
    let entries = start.checked_add(2).ok_or_else(invalid)?;
    let next = entries
        .checked_add(count.checked_mul(12).ok_or_else(invalid)?)
        .ok_or_else(invalid)?;
    let next_ifd = read32(next)? as usize;
    let chained = next_ifd != 0;
    if chained && policy != Policy::RetainedJpeg {
        return Err(invalid());
    }
    if chained && (next_ifd < 8 || next_ifd >= t.len()) {
        return Err(invalid());
    }
    let mut orientation = None;
    let mut orientation_only = !chained;
    let mut normalized = t.to_vec();
    for index in 0..count {
        let entry = entries + index * 12;
        let tag = read16(entry)?;
        let kind = read16(entry + 2)?;
        let n = read32(entry + 4)? as usize;
        let unit = match kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 => 4,
            5 | 10 | 12 => 8,
            _ => return Err(invalid()),
        };
        let size = n.checked_mul(unit).ok_or_else(invalid)?;
        if size > 4 {
            let offset = usize::try_from(read32(entry + 8)?).map_err(|_| invalid())?;
            if offset < 8 || offset.checked_add(size).filter(|v| *v <= t.len()).is_none() {
                return Err(invalid());
            }
        }
        if tag != 0x0112 {
            orientation_only = false;
        }
        if tag == 0x0112 {
            let unspecified_long = policy == Policy::RetainedPng && kind == 4 && read32(entry + 8)? == 0;
            if orientation.is_some() || (kind != 3 && !unspecified_long) || n != 1 {
                return Err(invalid());
            }
            let value = read16(entry + 8)?;
            if value > 8 || (value == 0 && policy == Policy::Strict) || read16(entry + 10)? != 0 {
                return Err(invalid());
            }
            orientation = Some(if value == 0 { 1 } else { value as u8 });
            if value == 0 { orientation_only = false; }
            normalized[entry + 8..entry + 10].copy_from_slice(if little {
                &[1, 0]
            } else {
                &[0, 1]
            });
        }
    }
    Ok(ExifOrientation {
        orientation: orientation.unwrap_or(1),
        normalized_tiff: normalized,
        orientation_only,
    })
}
impl ExifOrientation {
    pub fn is_orientation_only(&self) -> bool {
        self.orientation_only
    }
    /// `decoded_exif` is TIFF data extracted from JXL, without the JPEG EXIF prefix.
    pub fn matches_normalized(&self, decoded_exif: &[u8]) -> bool {
        self.normalized_tiff == decoded_exif
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(orientation: u8, little: bool) -> Vec<u8> {
        let mut b = b"Exif\0\0".to_vec();
        if little {
            b.extend(b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0");
            b.extend([orientation, 0, 0, 0, 0, 0, 0, 0]);
        } else {
            b.extend(b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01");
            b.extend([0, orientation, 0, 0, 0, 0, 0, 0]);
        }
        b
    }

    #[test]
    fn long_zero_is_only_accepted_for_protected_png() {
        let mut data = fixture(0, false);
        data[19] = 4;
        assert!(png_is_upright(&data[6..]));
        assert!(inspect(&data).is_err());
        assert!(inspect_with_retained_source(&data).is_err());
        data[27] = 6;
        assert!(!png_is_upright(&data[6..]));
    }

    #[test]
    fn zero_orientation_requires_protected_source_and_normalizes_to_one() {
        for little in [false, true] {
            let data = fixture(0, little);
            assert!(inspect(&data).is_err());
            let parsed = inspect_with_retained_source(&data).unwrap();
            assert_eq!(parsed.orientation, 1);
            assert!(!parsed.is_orientation_only());
            assert!(parsed.matches_normalized(&fixture(1, little)[6..]));
            assert!(inspect_with_retained_source(&fixture(9, little)).is_err());
        }
    }
    #[test]
    fn all_orientations_and_both_endian_orders_are_checked() {
        for le in [true, false] {
            for o in 1..=8 {
                let x = fixture(o, le);
                let found = inspect(&x).unwrap();
                assert_eq!(found.orientation, o);
                assert!(found.matches_normalized(&fixture(1, le)[6..]));
                let mut changed = fixture(1, le);
                changed[10] ^= 1;
                assert!(!found.matches_normalized(&changed[6..]));
            }
        }
    }
    #[test]
    fn rejects_truncation_invalid_values_and_chained_ifds() {
        let mut x = fixture(6, false);
        x.pop();
        assert!(inspect(&x).is_err());
        let mut x = fixture(9, false);
        assert!(inspect(&x).is_err());
        x = fixture(1, false);
        *x.last_mut().unwrap() = 1;
        assert!(inspect(&x).is_err());
        let mut x = fixture(1, false);
        x[18] = 0xff;
        x[19] = 0xff;
        assert!(inspect(&x).is_err());
    }
    #[test]
    fn rejects_duplicate_orientation_and_external_data_offsets() {
        let mut duplicate = fixture(1, false);
        duplicate[14..16].copy_from_slice(&2u16.to_be_bytes());
        let entry = duplicate[16..28].to_vec();
        duplicate.splice(28..28, entry);
        assert!(inspect(&duplicate).is_err());
        let mut bad_offset = fixture(1, false);
        bad_offset[18..20].copy_from_slice(&4u16.to_be_bytes());
        bad_offset[20..24].copy_from_slice(&2u32.to_be_bytes());
        bad_offset[24..28].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(inspect(&bad_offset).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn real_asymmetric_jpeg_orientation_and_normalized_exif() {
        use std::{fs, path::Path, sync::atomic::AtomicBool, time::Duration};
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (magick, cjxl, djxl, info) = (
            bin.join("imagemagick/magick.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if [&magick, &cjxl, &djxl, &info].iter().any(|p| !p.is_file()) {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-exif-fixture-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        for o in [2u8, 6] {
            let source = root.join(format!("{o}.jpg"));
            let output = root.join(format!("{o}.jxl"));
            crate::process_runner::run_tool(
                &magick,
                &[
                    "-size".into(),
                    "13x7".into(),
                    "gradient:red-blue".into(),
                    "-interlace".into(),
                    "none".into(),
                    source.as_os_str().into(),
                ],
                &cancel,
                timeout,
            )
            .unwrap();
            let mut jpeg = fs::read(&source).unwrap();
            let exif = fixture(o, false);
            let mut segment = vec![0xff, 0xe1];
            segment.extend(((exif.len() + 2) as u16).to_be_bytes());
            segment.extend(&exif);
            jpeg.splice(2..2, segment);
            fs::write(&source, &jpeg).unwrap();
            let parsed = inspect(&exif).unwrap();
            crate::process_runner::run_tool(
                &cjxl,
                &[
                    source.as_os_str().into(),
                    output.as_os_str().into(),
                    "--lossless_jpeg=0".into(),
                    "--distance=0.1".into(),
                    "--num_threads=1".into(),
                ],
                &cancel,
                timeout,
            )
            .unwrap();
            let report = crate::process_runner::run_tool(
                &info,
                &["-v".into(), output.as_os_str().into()],
                &cancel,
                timeout,
            )
            .unwrap();
            assert!(crate::verification::verify_exact_orientation(
                &report.stdout,
                o
            ));
            let extracted = crate::process_runner::run_tool_binary(
                &djxl,
                &[
                    output.as_os_str().into(),
                    "-".into(),
                    "--output_format=exif".into(),
                    "--num_threads=1".into(),
                ],
                &cancel,
                timeout,
                65533,
            )
            .unwrap();
            assert!(parsed.matches_normalized(&extracted));
            let reference = crate::process_runner::run_tool_binary(
                &magick,
                &[
                    source.as_os_str().into(),
                    "-auto-orient".into(),
                    "-colorspace".into(),
                    "sRGB".into(),
                    "-depth".into(),
                    "8".into(),
                    "RGB:-".into(),
                ],
                &cancel,
                timeout,
                13 * 7 * 3,
            )
            .unwrap();
            let bytes = crate::process_runner::run_tool_binary(
                &djxl,
                &[
                    output.as_os_str().into(),
                    "-".into(),
                    "--output_format=png".into(),
                    "--bits_per_sample=8".into(),
                    "--color_space=RGB_D65_SRG_Rel_SRG".into(),
                    "--num_threads=1".into(),
                ],
                &cancel,
                timeout,
                65536,
            )
            .unwrap();
            let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            let mut decoded = vec![0; reader.output_buffer_size()];
            let frame = reader.next_frame(&mut decoded).unwrap();
            decoded.truncate(frame.buffer_size());
            assert_eq!(
                (frame.width, frame.height),
                if o >= 5 { (7, 13) } else { (13, 7) }
            );
            assert_eq!(decoded.len(), reference.len());
            let difference: usize = decoded
                .iter()
                .zip(&reference)
                .map(|(a, b)| a.abs_diff(*b) as usize)
                .sum();
            assert!(
                difference < reference.len() * 20,
                "orientation or colors differ"
            );
            assert_eq!(fs::read(&source).unwrap(), jpeg);
        }
        fs::remove_dir_all(root).unwrap();
    }
}
