//! Ancillary chunks that may be removed from the encoder input only.
//! Original protection independently rejects these as evidence of a plain PNG.
use super::invalid;
use std::io;

pub(super) const IEND: &[u8] = b"\x00\x00\x00\x00IEND\xaeB\x60\x82";

#[derive(Default)]
pub(super) struct Ancillary {
    provenance: bool,
    exif: Option<Vec<u8>>,
    duplicated_exif: bool,
    significant_bits: bool,
    offsets: bool,
}

impl Ancillary {
    pub(super) fn accept(
        &mut self,
        chunk: &[u8],
        color: u8,
        depth: u8,
        data_started: bool,
        palette_started: bool,
    ) -> io::Result<()> {
        let end = chunk.len() - 4;
        if !valid_crc(chunk) {
            return Err(invalid("Invalid PNG metadata checksum"));
        }
        let body = &chunk[8..end];
        match &chunk[4..8] {
            // A JUMBF box may contain signed provenance for the original.
            // Check framing only. Never claim it authenticates a re-encode.
            b"caBX"
                if !self.provenance
                    && !data_started
                    && body.len() >= 8
                    && body[4..8] == *b"jumb"
                    && body[..4] == (body.len() as u32).to_be_bytes() =>
            {
                self.provenance = true
            }
            b"eXIf" if self.exif.is_none() => {
                if !crate::jpeg_exif::png_is_upright(body) {
                    return Err(invalid("Unsupported PNG EXIF orientation"));
                }
                self.exif = Some(body.to_vec());
            }
            b"eXIf" if !self.duplicated_exif && self.exif.as_deref() == Some(body) => {
                self.duplicated_exif = true;
            }
            b"sBIT"
                if !self.significant_bits
                    && !data_started
                    && !palette_started
                    && body.len()
                        == match color {
                            0 => 1,
                            2 | 3 => 3,
                            4 => 2,
                            6 => 4,
                            _ => 0,
                        }
                    && body
                        .iter()
                        .all(|&v| v == if color == 3 { 8 } else { depth }) =>
            {
                self.significant_bits = true
            }
            b"oFFs" if !self.offsets && !data_started && body.len() == 9 && body[8] <= 1 => {
                self.offsets = true
            }
            _ => {
                return Err(invalid(
                    "PNG has unsupported, duplicate or misplaced metadata",
                ))
            }
        }
        Ok(())
    }
}

// The compact CC0 uRGB profile gives identical 8-bit RGB samples when
// transformed to sRGB (all 256^3 combinations checked with LittleCMS).
// Its approximate TRC is not interchangeable at higher precision.
pub(super) fn compact_urgb(profile: &[u8], color: u8, depth: u8) -> bool {
    use sha2::{Digest, Sha256};
    depth == 8
        && matches!(color, 2 | 6)
        && profile.len() == 456
        && format!("{:x}", Sha256::digest(profile))
            == "0a8a33aea66a6f154a5642ebe168ef287e73265d9f7b51c42a45e6eedbacda7a"
}

pub(super) fn valid_crc(chunk: &[u8]) -> bool {
    let end = chunk.len() - 4;
    let mut crc = flate2::Crc::new();
    crc.update(&chunk[4..end]);
    crc.sum().to_be_bytes() == chunk[end..]
}

// An overwrite without truncation can leave a fragment of an old 8 KiB
// IDAT followed by complete IDAT chunks and IEND. Never scan beyond one
// partial chunk, accept another image, or pass these bytes to the encoder.
pub(super) fn stale_image_tail(tail: &[u8]) -> bool {
    if tail.len() > 65536
        || !tail.ends_with(IEND)
        || tail.windows(8).any(|v| v == b"\x89PNG\r\n\x1a\n")
    {
        return false;
    }
    let Some(start) = tail
        .windows(8)
        .take(8205)
        .position(|v| v == b"\0\0\x20\0IDAT")
    else {
        return false;
    };
    let mut rest = &tail[start..];
    while rest.len() >= 12 && &rest[4..8] == b"IDAT" {
        let n = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        if !(1..=8192).contains(&n) || rest.len() < n + 12 || !valid_crc(&rest[..n + 12]) {
            return false;
        }
        rest = &rest[n + 12..];
        if n < 8192 {
            break;
        }
    }
    rest == IEND
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixel_conversion::{inspect_png, normalize_png_color_chunks};
    use std::fs;

    fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut raw = (data.len() as u32).to_be_bytes().to_vec();
        raw.extend(name);
        raw.extend(data);
        let mut crc = flate2::Crc::new();
        crc.update(&raw[4..]);
        raw.extend(crc.sum().to_be_bytes());
        raw
    }

    #[test]
    fn ancillary_png_input_is_normalized_without_modifying_original() {
        let path = std::env::temp_dir().join(format!("{}.png", uuid::Uuid::new_v4()));
        let mut plain = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut plain, 1, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[1, 2, 3]).unwrap();
        }
        let mut source = plain[..33].to_vec();
        source.extend(chunk(b"sBIT", &[8; 3]));
        source.extend(chunk(b"caBX", b"\0\0\0\x0cjumbdata"));
        source.extend(chunk(b"oFFs", &[0; 9]));
        source.extend(&plain[33..plain.len() - 12]);
        let exif = chunk(b"eXIf", b"MM\0*\0\0\0\x08\0\0\0\0\0\0");
        source.extend(&exif);
        source.extend(&exif);
        plain.splice(plain.len() - 12..plain.len() - 12, exif);
        source.extend(IEND);
        source.extend(IEND);
        fs::write(&path, &source).unwrap();
        assert!(inspect_png(&path, true).unwrap().1);
        assert!(inspect_png(&path, false).is_err());
        assert_eq!(
            normalize_png_color_chunks(&path, 4096, true)
                .unwrap()
                .unwrap(),
            plain
        );
        assert_eq!(fs::read(&path).unwrap(), source);
        source.push(0);
        fs::write(&path, &source).unwrap();
        assert!(inspect_png(&path, true).is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn stale_tail_requires_a_bounded_run_of_valid_idats_and_an_exact_end() {
        let mut tail = vec![1; 4000];
        tail.extend(chunk(b"IDAT", &[4; 8192]));
        tail.extend(chunk(b"IDAT", &[7; 512]));
        tail.extend(IEND);
        assert!(stale_image_tail(&tail));
        assert!(!stale_image_tail(&tail[..tail.len() - 1]));
        assert!(!stale_image_tail(&[&[0; 8205][..], &tail].concat()));
        assert!(!stale_image_tail(
            &[&b"\x89PNG\r\n\x1a\n"[..], &tail].concat()
        ));
        tail[4020] ^= 1;
        assert!(!stale_image_tail(&tail));
    }

    #[test]
    fn duplicate_exif_must_be_identical_and_occurs_at_most_twice() {
        let mut meta = Ancillary::default();
        let exif = chunk(b"eXIf", b"MM\0*\0\0\0\x08\0\0\0\0\0\0");
        let other = chunk(b"eXIf", b"II*\0\x08\0\0\0\0\0\0\0\0\0");
        assert!(meta.accept(&exif, 6, 8, false, false).is_ok());
        assert!(meta.accept(&other, 6, 8, true, false).is_err());
        assert!(meta.accept(&exif, 6, 8, true, false).is_ok());
        assert!(meta.accept(&exif, 6, 8, true, false).is_err());
    }

    #[test]
    fn ancillary_png_rejects_ambiguous_or_corrupt_chunks() {
        let mut meta = Ancillary::default();
        let mut valid = chunk(b"sBIT", &[8; 3]);
        assert!(meta.accept(&valid, 2, 8, true, false).is_err());
        assert!(meta.accept(&valid, 2, 8, false, true).is_err());
        assert!(meta.accept(&valid, 2, 8, false, false).is_ok());
        assert!(meta.accept(&valid, 2, 8, false, false).is_err());
        valid[8] ^= 1;
        for bad in [
            valid,
            chunk(b"sBIT", &[8, 8]),
            chunk(b"oFFs", &[2; 9]),
            chunk(b"caBX", b"\0\0\0\x08jumbextra"),
            chunk(
                b"eXIf",
                b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0",
            ),
        ] {
            assert!(Ancillary::default()
                .accept(&bad, 2, 8, false, false)
                .is_err());
        }
    }
}
