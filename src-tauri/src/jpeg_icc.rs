//! Bounded JPEG ICC APP2 assembly and independent exact JXL profile comparison.
//! A matching profile does not establish visual equivalence or authorize source actions.
use std::{
    io::{self, Read},
    path::Path,
    sync::atomic::AtomicBool,
    time::Duration,
};
const MAX_JPEG: u64 = 64 * 1024 * 1024;
const MAX_PROFILE: usize = 4 * 1024 * 1024;
// Shared by JPEG re-encoding admission and ICC profile extraction. Both
// account for 64 bytes per pixel plus fixed overhead in the job reservation.
pub(crate) const MAX_LOSSY_PIXELS: u64 = 80 * 1024 * 1024;
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid or ambiguous JPEG ICC profile",
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbProfile(Vec<u8>);
impl RgbProfile {
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}
fn validate(profile: Vec<u8>) -> io::Result<RgbProfile> {
    if profile.len() < 132
        || profile.len() > MAX_PROFILE
        || u32::from_be_bytes(profile[0..4].try_into().unwrap()) as usize != profile.len()
        || &profile[36..40] != b"acsp"
        || &profile[16..20] != b"RGB "
        || !matches!(&profile[20..24], b"XYZ " | b"Lab ")
    {
        return Err(invalid());
    }
    let count = u32::from_be_bytes(profile[128..132].try_into().unwrap()) as usize;
    let end = 132usize
        .checked_add(count.checked_mul(12).ok_or_else(invalid)?)
        .filter(|v| *v <= profile.len())
        .ok_or_else(invalid)?;
    for tag in profile[132..end].chunks_exact(12) {
        let offset = u32::from_be_bytes(tag[4..8].try_into().unwrap()) as usize;
        let len = u32::from_be_bytes(tag[8..12].try_into().unwrap()) as usize;
        if offset < end
            || offset
                .checked_add(len)
                .filter(|v| *v <= profile.len())
                .is_none()
        {
            return Err(invalid());
        }
    }
    Ok(RgbProfile(profile))
}
/// Reads a bounded JPEG, accepting only a complete ordered ICC chunk set.
/// Callers must pin and revalidate the source independently.
pub fn assemble(path: &Path) -> io::Result<Option<RgbProfile>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_JPEG + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_JPEG {
        return Err(invalid());
    }
    assemble_bytes(&bytes)
}
fn assemble_bytes(bytes: &[u8]) -> io::Result<Option<RgbProfile>> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return Err(invalid());
    }
    let (mut pos, mut chunks, mut total, mut scans, mut markers) = (
        2usize,
        Vec::<Option<Vec<u8>>>::new(),
        0usize,
        0usize,
        0usize,
    );
    loop {
        if bytes.get(pos) != Some(&0xff) || markers >= 8192 {
            return Err(invalid());
        }
        markers += 1;
        while bytes.get(pos) == Some(&0xff) {
            pos += 1;
        }
        let marker = *bytes.get(pos).ok_or_else(invalid)?;
        pos += 1;
        if marker == 0xd9 {
            if pos != bytes.len() || scans == 0 {
                return Err(invalid());
            }
            break;
        }
        if marker == 0 || marker == 0xd8 || (0xd0..=0xd7).contains(&marker) {
            return Err(invalid());
        }
        let lenbytes = bytes.get(pos..pos + 2).ok_or_else(invalid)?;
        let len = u16::from_be_bytes([lenbytes[0], lenbytes[1]]) as usize;
        if len < 2 {
            return Err(invalid());
        }
        let end = pos
            .checked_add(len)
            .filter(|v| *v <= bytes.len())
            .ok_or_else(invalid)?;
        let data = &bytes[pos + 2..end];
        pos = end;
        if marker == 0xe2 {
            if data.len() < 14 || &data[..12] != b"ICC_PROFILE\0" {
                return Err(invalid());
            }
            let seq = data[12] as usize;
            let count = data[13] as usize;
            if seq == 0 || count == 0 || seq > count {
                return Err(invalid());
            }
            if chunks.is_empty() {
                chunks.resize_with(count, || None);
            } else if chunks.len() != count {
                return Err(invalid());
            }
            if chunks[seq - 1].is_some() {
                return Err(invalid());
            }
            total = total
                .checked_add(data.len() - 14)
                .filter(|v| *v <= MAX_PROFILE)
                .ok_or_else(invalid)?;
            chunks[seq - 1] = Some(data[14..].to_vec());
        }
        if marker == 0xda {
            scans += 1;
            if scans > 128 {
                return Err(invalid());
            }
            let mut found = false;
            while pos < bytes.len() {
                if bytes[pos] != 0xff {
                    pos += 1;
                    continue;
                }
                let start = pos;
                pos += 1;
                while bytes.get(pos) == Some(&0xff) {
                    pos += 1;
                }
                let next = *bytes.get(pos).ok_or_else(invalid)?;
                pos += 1;
                match next {
                    0x00 | 0xd0..=0xd7 => {}
                    _ => {
                        pos = start;
                        found = true;
                        break;
                    }
                }
            }
            if !found {
                return Err(invalid());
            }
        }
    }
    if chunks.is_empty() {
        return Ok(None);
    }
    let mut profile = Vec::with_capacity(total);
    for chunk in chunks {
        profile.extend(chunk.ok_or_else(invalid)?);
    }
    Ok(Some(validate(profile)?))
}
// Only recognize one complete APP11 superbox with a C2PA description and
// one contained manifest. Framing is not evidence of authenticity. Signed
// provenance belongs to the original, never to the re-encoded pixels.
fn single_c2pa_box(data: &[u8]) -> bool {
    const DESCRIPTION: &[u8] = b"\0\0\0\x1ejumdc2pa\0\x11\0\x10\x80\0\0\xaa\0\x38\x9b\x71\x03c2pa\0";
    data.len() >= 79
        && data.starts_with(b"JP")
        && matches!(&data[4..8], [0, 0, 0, 0] | [0, 0, 0, 1])
        && data[8..12] == ((data.len() - 8) as u32).to_be_bytes()
        && &data[12..16] == b"jumb"
        && &data[16..46] == DESCRIPTION
        && data[46..50] == ((data.len() - 46) as u32).to_be_bytes()
        && &data[50..54] == b"jumb"
        && &data[58..78] == b"jumdc2ma\0\x11\0\x10\x80\0\0\xaa\0\x38\x9b\x71"
        && (25..=data.len() - 54).contains(&(u32::from_be_bytes(data[54..58].try_into().unwrap()) as usize))
}

/// Validate and remove only recognized metadata before parsing the original
/// JPEG frame. Unexpected metadata remains visible to the strict JPEG parser.
pub struct PhotoEvidence {
    pub frame: crate::jpeg_inspection::JpegEvidence,
    pub exif: Option<crate::jpeg_exif::ExifOrientation>,
    pub icc: Option<RgbProfile>,
    pub ancillary_metadata: bool,
    pub windows_srgb: bool,
    pub normalize_profile: bool,
}
pub fn inspect_photo(path: &Path, approved_srgb: &Path) -> io::Result<PhotoEvidence> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_JPEG + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_JPEG || !bytes.starts_with(&[0xff, 0xd8]) {
        return Err(invalid());
    }
    let icc = assemble_bytes(&bytes)?;
    let mut windows_srgb = false;
    let mut normalize_profile = false;
    if let Some(profile) = icc.as_ref() {
        let mut approved = Vec::new();
        std::fs::File::open(approved_srgb)?
            .take((MAX_PROFILE + 1) as u64)
            .read_to_end(&mut approved)?;
        let known_windows_profile = crate::srgb_profile::is_windows_srgb(profile.bytes());
        normalize_profile = crate::srgb_profile::is_compact_c2(profile.bytes());
        windows_srgb = known_windows_profile;
        if profile.bytes() != validate(approved)?.bytes()
            && !known_windows_profile && !normalize_profile
        {
            // Normalize other valid RGB profiles through the color-managed
            // independent decoder, retaining the source as protected metadata.
            normalize_profile = true;
        }
    }
    let mut exif = None;
    let mut ancillary_metadata = false;
    let (mut ducky, mut c2pa) = (false, false);
    let mut jfif = false;
    let mut adobe_ycbcr = false;
    let mut unmarked_ycbcr = false;
    let mut cleaned = vec![0xff, 0xd8];
    let mut pos = 2usize;
    loop {
        let start = pos;
        if bytes.get(pos) != Some(&0xff) {
            return Err(invalid());
        }
        while bytes.get(pos) == Some(&0xff) {
            pos += 1;
        }
        let marker = *bytes.get(pos).ok_or_else(invalid)?;
        pos += 1;
        if marker == 0xda {
            cleaned.extend_from_slice(&bytes[start..]);
            break;
        }
        let lenbytes = bytes.get(pos..pos + 2).ok_or_else(invalid)?;
        let len = u16::from_be_bytes([lenbytes[0], lenbytes[1]]) as usize;
        if len < 2 {
            return Err(invalid());
        }
        let end = pos
            .checked_add(len)
            .filter(|v| *v <= bytes.len())
            .ok_or_else(invalid)?;
        let data = &bytes[pos + 2..end];
        match marker {
            0xc0 | 0xc2 => {
                // In the absence of JFIF, Adobe or EXIF, accept only the
                // conventional 1/2/3 YCbCr identifiers and matching chroma
                // sampling. RGB component identifiers are not interchangeable.
                unmarked_ycbcr = data.len() == 15
                    && [data[6], data[9], data[12]] == [1, 2, 3]
                    && data[10] == data[13]
                    && (data[7] >> 4) >= (data[10] >> 4)
                    && (data[7] & 15) >= (data[10] & 15);
                cleaned.extend_from_slice(&bytes[start..end]);
            }
            0xe1 => {
                if data.starts_with(b"Exif\0\0") {
                    if exif.is_some() { return Err(invalid()); }
                    let parsed = crate::jpeg_exif::inspect_with_retained_source(data)?;
                    ancillary_metadata |= !parsed.is_orientation_only();
                    exif = Some(parsed);
                } else if data.starts_with(b"http://ns.adobe.com/xap/1.0/\0") {
                    ancillary_metadata = true;
                } else {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "Unsupported JPEG APP1 metadata"));
                }
            }
            0xe2 => {
                if icc.is_none() {
                    return Err(invalid());
                }
            }
            0xed if data.starts_with(b"Photoshop 3.0\0") => { ancillary_metadata = true; }
            // Photoshop Save for Web quality only, followed by the terminator.
            0xec if !ducky && data.len() == 15 && data.starts_with(b"Ducky\0\x01\0\x04\0\0\0")
                && data[12] <= 100 && data[13..] == [0, 0] => {
                ducky = true;
                ancillary_metadata = true;
            }
            0xeb if !c2pa && single_c2pa_box(data) => {
                c2pa = true;
                ancillary_metadata = true;
            }
            // Comments are ancillary; retain the original under the metadata
            // protection policy instead of feeding the comment to the strict
            // frame inspector or claiming that it survived conversion.
            0xfe => { ancillary_metadata = true; }
            0xee if data.len() == 12 && data.starts_with(b"Adobe") && data[11] == 1 && !adobe_ycbcr => { adobe_ycbcr = true; }
            0xe0 if data.starts_with(b"JFIF\0") => { jfif = true; cleaned.extend_from_slice(&bytes[start..end]); }
            _ => cleaned.extend_from_slice(&bytes[start..end]),
        }
        pos = end;
    }
    if !jfif {
        if !adobe_ycbcr && exif.is_none() && !unmarked_ycbcr {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Untagged JPEG color layout is ambiguous"));
        }
        // Some untagged JPEGs have conventional YCbCr component IDs but no
        // APP0 marker. Supply one only to the inspection buffer; the strict
        // frame parser still rejects ambiguous layouts and unexpected markers.
        // Untagged color remains an assumption and does not authorize source
        // actions. The source itself is never modified.
        cleaned.splice(2..2, [0xff,0xe0,0x00,0x10,b'J',b'F',b'I',b'F',0,1,1,0,0,1,0,1,0,0]);
    }
    let mut frame = crate::jpeg_inspection::inspect_lossy_bytes(&cleaned)?;
    if let Some(value) = exif.as_ref() {
        frame.orientation = value.orientation;
    }
    ancillary_metadata |= normalize_profile;
    Ok(PhotoEvidence { frame, exif, icc, ancillary_metadata, windows_srgb, normalize_profile })
}

/// Must be called while the JXL stage is identity-pinned; revalidate after return.
/// An exact ICC match is necessary but does not prove equivalent decoded colors.
pub fn verify_jxl_profile(
    output: &Path,
    magick: &Path,
    expected: &RgbProfile,
    pixels: u64,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<()> {
    let path = output
        .to_str()
        .filter(|s| !s.contains(['[', ']', '%', '\r', '\n']))
        .ok_or_else(invalid)?;
    // ImageMagick must decode the image to export its ICC profile. Scale both
    // caches with the image rather than rejecting valid larger images at the
    // old fixed limits. Their combined ceiling stays within the caller's
    // dimension-based JPEG memory reservation.
    let (memory, map) = profile_cache_limits(pixels)?;
    let data = crate::process_runner::run_tool_binary(
        magick,
        &[
            "-limit".into(),
            "thread".into(),
            "1".into(),
            "-limit".into(),
            "memory".into(),
            memory.to_string().into(),
            "-limit".into(),
            "map".into(),
            map.to_string().into(),
            "-limit".into(),
            "disk".into(),
            "0".into(),
            format!("JXL:{path}").into(),
            "ICC:-".into(),
        ],
        cancel,
        timeout,
        MAX_PROFILE,
    )
    .map_err(io::Error::other)?;
    if validate(data)? != *expected {
        return Err(invalid());
    }
    Ok(())
}

fn profile_cache_limits(pixels: u64) -> io::Result<(u64, u64)> {
    if pixels == 0 || pixels > MAX_LOSSY_PIXELS {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid JPEG pixel count"));
    }
    let pixel_cache = pixels.checked_mul(32).ok_or_else(invalid)?;
    Ok((128 * 1024 * 1024 + pixel_cache, 256 * 1024 * 1024 + pixel_cache))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> Vec<u8> {
        let mut p = vec![0u8; 132];
        p[0..4].copy_from_slice(&132u32.to_be_bytes());
        p[16..20].copy_from_slice(b"RGB ");
        p[20..24].copy_from_slice(b"XYZ ");
        p[36..40].copy_from_slice(b"acsp");
        p
    }
    fn jpeg(chunks: &[(u8, u8, &[u8])]) -> Vec<u8> {
        let mut b = vec![0xff, 0xd8];
        for (n, t, p) in chunks {
            let len = (p.len() + 16) as u16;
            b.extend([0xff, 0xe2]);
            b.extend(len.to_be_bytes());
            b.extend(b"ICC_PROFILE\0");
            b.extend([*n, *t]);
            b.extend(*p);
        }
        b.extend([0xff, 0xda, 0, 2, 0x42, 0xff, 0xd9]);
        b
    }
    #[test]
    fn joins_out_of_order_and_rejects_bad_chunk_sets() {
        let p = profile();
        let b = jpeg(&[(2, 2, &p[60..]), (1, 2, &p[..60])]);
        assert_eq!(assemble_bytes(&b).unwrap().unwrap().bytes(), p);
        for b in [
            jpeg(&[(1, 2, &p)]),
            jpeg(&[(1, 1, &p), (1, 1, &p)]),
            jpeg(&[(0, 1, &p)]),
            jpeg(&[(1, 2, &p), (2, 3, &p)]),
        ] {
            assert!(assemble_bytes(&b).is_err());
        }
    }
    #[test]
    fn rejects_invalid_profile_and_jpeg_trailing_bytes() {
        let mut p = profile();
        p[16..20].copy_from_slice(b"CMYK");
        assert!(assemble_bytes(&jpeg(&[(1, 1, &p)])).is_err());
        let mut b = jpeg(&[(1, 1, &profile())]);
        b.push(0);
        assert!(assemble_bytes(&b).is_err());
    }
    #[test]
    fn rejects_bad_tag_bounds_and_oversized_profiles() {
        let mut p = profile();
        p.extend([0; 12]);
        p[0..4].copy_from_slice(&144u32.to_be_bytes());
        p[128..132].copy_from_slice(&1u32.to_be_bytes());
        p[136..140].copy_from_slice(&u32::MAX.to_be_bytes());
        p[140..144].copy_from_slice(&4u32.to_be_bytes());
        assert!(assemble_bytes(&jpeg(&[(1, 1, &p)])).is_err());
        let block = vec![0u8; 60000];
        let parts: Vec<_> = (1..=71).map(|i| (i, 71, block.as_slice())).collect();
        assert!(assemble_bytes(&jpeg(&parts)).is_err());
    }
    #[test]
    fn profile_cache_limits_scale_within_jpeg_memory_reservation() {
        for pixels in [1, 4096 * 4096, MAX_LOSSY_PIXELS] {
            let (memory, map) = profile_cache_limits(pixels).unwrap();
            assert!(memory >= pixels * 32);
            assert!(memory + map <= (768 * 1024 * 1024u64).max(pixels * 64 + 384 * 1024 * 1024));
        }
        assert!(profile_cache_limits(0).is_err());
        assert!(profile_cache_limits(MAX_LOSSY_PIXELS + 1).is_err());
    }
    #[test]
    fn bounded_quality_and_provenance_markers_require_protected_originals() {
        let root = std::env::temp_dir().join(format!("jpeg-ancillary-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("source.jpg");
        let check = |marker: u8, data: &[u8], duplicate: bool| {
            let mut bytes = vec![0xff, 0xd8];
            let mut segment = |kind: u8, payload: &[u8]| {
                bytes.extend([0xff, kind]);
                bytes.extend(((payload.len() + 2) as u16).to_be_bytes());
                bytes.extend(payload);
            };
            segment(marker, data);
            if duplicate { segment(marker, data); }
            segment(0xdb, &[0; 65]);
            segment(0xc4, &[0; 17]);
            segment(0xc0, &[8, 0, 2, 0, 3, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
            segment(0xda, &[3, 1, 0, 2, 0, 3, 0, 0, 63, 0]);
            bytes.extend([0x31, 0xff, 0xd9]);
            std::fs::write(&path, &bytes).unwrap();
            let result = inspect_photo(&path, &root.join("unused.icc"));
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            result
        };
        let mut quality = *b"Ducky\0\x01\0\x04\0\0\0P\0\0";
        let mut provenance = [
            b"JP\xf7\0\0\0\0\0\0\0\0\x47jumb".as_slice(),
            b"\0\0\0\x1ejumdc2pa\0\x11\0\x10\x80\0\0\xaa\0\x38\x9b\x71\x03c2pa\0",
            b"\0\0\0\x21jumb\0\0\0\x19jumdc2ma\0\x11\0\x10\x80\0\0\xaa\0\x38\x9b\x71\0",
        ].concat();
        for (marker, body) in [(0xec, quality.as_slice()), (0xeb, provenance.as_slice())] {
            assert!(check(marker, body, false).unwrap().ancillary_metadata);
            assert!(check(marker, body, true).is_err());
            assert!(check(marker, &body[..body.len() - 1], false).is_err());
        }
        quality[12] = 101;
        assert!(check(0xec, &quality, false).is_err());
        for offset in [7, 11, 20, 49, 57, 62] {
            provenance[offset] ^= 0x80;
            assert!(check(0xeb, &provenance, false).is_err());
            provenance[offset] ^= 0x80;
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn accepts_conventional_unmarked_jpeg_but_rejects_ambiguous_components() {
        let root = std::env::temp_dir().join(format!("jpeg-no-jfif-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("input.jpg");
        let mut bytes = vec![0xff, 0xd8];
        let segment = |out: &mut Vec<u8>, marker: u8, data: &[u8]| {
            out.extend([0xff, marker]);
            out.extend(((data.len() + 2) as u16).to_be_bytes());
            out.extend(data);
        };
        segment(&mut bytes, 0xdb, &[0; 65]);
        segment(&mut bytes, 0xfe, b"source comment");
        segment(&mut bytes, 0xc4, &[0; 17]);
        segment(&mut bytes, 0xc0, &[8, 0, 2, 0, 3, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
        segment(&mut bytes, 0xda, &[3, 1, 0, 2, 0, 3, 0, 0, 63, 0]);
        bytes.extend([0x31, 0xff, 0xd9]);
        std::fs::write(&path, &bytes).unwrap();
        let evidence = inspect_photo(&path, &root.join("unused.icc")).unwrap();
        assert_eq!((evidence.frame.width, evidence.frame.height), (3, 2));
        assert!(evidence.icc.is_none());
        assert!(evidence.ancillary_metadata);
        let sof = bytes.windows(2).position(|v| v == [0xff, 0xc0]).unwrap();
        bytes[sof + 10] = b'R';
        std::fs::write(&path, &bytes).unwrap();
        assert!(inspect_photo(&path, &root.join("unused.icc")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn real_profile_survives_lossy_jxl_and_mismatch_is_rejected() {
        use std::{fs, sync::atomic::AtomicBool};
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (magick, cjxl, profile) = (
            bin.join("imagemagick/magick.exe"),
            bin.join("cjxl.exe"),
            bin.join("imagemagick/sRGB.icc"),
        );
        if [&magick, &cjxl, &profile].iter().any(|p| !p.is_file()) {
            return;
        }
        let root = std::env::temp_dir().join(format!("jpeg-icc-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.jpg");
        let output = root.join("output.jxl");
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "13x7".into(),
                "gradient:red-blue".into(),
                "-profile".into(),
                profile.as_os_str().into(),
                source.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        let expected = assemble(&source).unwrap().unwrap();
        let approved = inspect_photo(&source, &profile).unwrap();
        assert!(approved.icc.is_some());
        let mut changed = before.clone();
        let icc = changed
            .windows(12)
            .position(|v| v == b"ICC_PROFILE\0")
            .unwrap();
        changed[icc + 14 + 100] ^= 1;
        let other = root.join("other-profile.jpg");
        fs::write(&other, &changed).unwrap();
        assert!(inspect_photo(&other, &profile).unwrap().normalize_profile);
        assert_eq!(expected.bytes(), fs::read(&profile).unwrap());
        crate::process_runner::run_tool(
            &cjxl,
            &[
                source.as_os_str().into(),
                output.as_os_str().into(),
                "--lossless_jpeg=0".into(),
                "--distance=1".into(),
                "--num_threads=1".into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        verify_jxl_profile(&output, &magick, &expected, 13 * 7, &cancel, timeout).unwrap();
        let mut wrong = expected.clone();
        wrong.0[100] ^= 1;
        assert!(verify_jxl_profile(&output, &magick, &wrong, 13 * 7, &cancel, timeout).is_err());
        assert_eq!(fs::read(&source).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }
}
