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
/// Validate and remove only recognized APP1/APP2 before parsing the original
/// JPEG frame. Unexpected metadata remains visible to the strict JPEG parser.
pub struct PhotoEvidence {
    pub frame: crate::jpeg_inspection::JpegEvidence,
    pub exif: Option<crate::jpeg_exif::ExifOrientation>,
    pub icc: Option<RgbProfile>,
    pub ancillary_metadata: bool,
    pub windows_srgb: bool,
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
    if let Some(profile) = icc.as_ref() {
        let mut approved = Vec::new();
        std::fs::File::open(approved_srgb)?
            .take((MAX_PROFILE + 1) as u64)
            .read_to_end(&mut approved)?;
        // Windows' standard sRGB IEC61966-2.1 profile is also widespread in
        // JPEGs. Identify the exact profile, not its editable description.
        use sha2::{Digest, Sha256};
        const WINDOWS_SRGB_SHA256: [u8; 32] = [
            0x2b, 0x3a, 0xa1, 0x64, 0x57, 0x79, 0xa9, 0xe6, 0x34, 0x74, 0x4f, 0xaf,
            0x9b, 0x01, 0xe9, 0x10, 0x2b, 0x0c, 0x9b, 0x88, 0xfd, 0x6d, 0xec, 0xed,
            0x79, 0x34, 0xdf, 0x86, 0xb9, 0x49, 0xaf, 0x7e,
        ];
        // The ICC header's rendering intent can differ without changing the
        // profile's color definition. Accept only the two observed intents.
        let mut windows_candidate = profile.bytes().to_vec();
        let known_windows_profile = windows_candidate.len() == 3144
            && matches!(&windows_candidate[64..68], [0, 0, 0, 0] | [0, 0, 0, 1])
            && { windows_candidate[67] = 0; Sha256::digest(&windows_candidate).as_slice() == WINDOWS_SRGB_SHA256 };
        windows_srgb = known_windows_profile;
        if profile.bytes() != validate(approved)?.bytes()
            && !known_windows_profile
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Unsupported JPEG color profile"));
        }
    }
    let mut exif = None;
    let mut ancillary_metadata = false;
    let mut jfif = false;
    let mut adobe_ycbcr = false;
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
            0xee if data.len() == 12 && data.starts_with(b"Adobe") && data[11] == 1 && !adobe_ycbcr => { adobe_ycbcr = true; }
            0xe0 if data.starts_with(b"JFIF\0") => { jfif = true; cleaned.extend_from_slice(&bytes[start..end]); }
            _ => cleaned.extend_from_slice(&bytes[start..end]),
        }
        pos = end;
    }
    if !jfif && adobe_ycbcr {
        // The strict frame parser expects a JFIF marker. Synthesize it only in
        // the inspection buffer for an Adobe YCbCr image; the source is never changed.
        cleaned.splice(2..2, [0xff,0xe0,0x00,0x10,b'J',b'F',b'I',b'F',0,1,1,0,0,1,0,1,0,0]);
    }
    let mut frame = crate::jpeg_inspection::inspect_lossy_bytes(&cleaned)?;
    if let Some(value) = exif.as_ref() {
        frame.orientation = value.orientation;
    }
    Ok(PhotoEvidence { frame, exif, icc, ancillary_metadata, windows_srgb })
}

/// Must be called while the JXL stage is identity-pinned; revalidate after return.
/// An exact ICC match is necessary but does not prove equivalent decoded colors.
pub fn verify_jxl_profile(
    output: &Path,
    magick: &Path,
    expected: &RgbProfile,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<()> {
    let path = output
        .to_str()
        .filter(|s| !s.contains(['[', ']', '%', '\r', '\n']))
        .ok_or_else(invalid)?;
    let data = crate::process_runner::run_tool_binary(
        magick,
        &[
            "-limit".into(),
            "thread".into(),
            "1".into(),
            "-limit".into(),
            "memory".into(),
            "128MiB".into(),
            "-limit".into(),
            "map".into(),
            "256MiB".into(),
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
        assert!(inspect_photo(&other, &profile).is_err());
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
        verify_jxl_profile(&output, &magick, &expected, &cancel, timeout).unwrap();
        let mut wrong = expected.clone();
        wrong.0[100] ^= 1;
        assert!(verify_jxl_profile(&output, &magick, &wrong, &cancel, timeout).is_err());
        assert_eq!(fs::read(&source).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }
}
