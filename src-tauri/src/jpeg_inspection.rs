//! Bounded JPEG marker evidence, not a JPEG decoder or conversion capability.
//! Only a narrow, single-scan baseline JFIF subset is accepted. Absence of an
//! ICC profile does not prove sRGB primaries or authorize original actions.
//! Callers must bind observations to a separately checked source snapshot and
//! independently decode the entropy data; marker parsing alone cannot do so.
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

const MAX_BYTES: u64 = 64 * 1024 * 1024;
#[derive(Debug, PartialEq, Eq)]
pub struct JpegEvidence {
    pub width: u16,
    pub height: u16,
    pub orientation: u8,
    pub color: &'static str,
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn inspect(path: &Path) -> io::Result<JpegEvidence> {
    inspect_with_progressive(path, false)
}

#[cfg(test)]
pub fn inspect_for_lossy(path: &Path) -> io::Result<JpegEvidence> {
    inspect_with_progressive(path, true)
}

fn inspect_with_progressive(path: &Path, progressive: bool) -> io::Result<JpegEvidence> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid("JPEG exceeds inspection size limit"));
    }
    if progressive {
        inspect_bytes(&bytes).or_else(|_| inspect_progressive(&bytes))
    } else {
        inspect_bytes(&bytes)
    }
}
pub(crate) fn inspect_lossy_bytes(bytes: &[u8]) -> io::Result<JpegEvidence> {
    inspect_bytes(bytes).or_else(|baseline| {
        inspect_progressive(bytes).map_err(|_| baseline)
    })
}

fn inspect_bytes(bytes: &[u8]) -> io::Result<JpegEvidence> {
    if bytes.len() as u64 > MAX_BYTES || !bytes.starts_with(&[0xff, 0xd8]) {
        return Err(invalid("Invalid JPEG start"));
    }
    let (mut pos, mut jfif, mut sof, mut dqt, mut dht, mut restart) =
        (2usize, false, None, false, false, false);
    loop {
        if pos + 2 > bytes.len() || bytes[pos] != 0xff {
            return Err(invalid("Invalid JPEG marker"));
        }
        while pos < bytes.len() && bytes[pos] == 0xff {
            pos += 1;
        }
        let marker = *bytes.get(pos).ok_or_else(|| invalid("Truncated marker"))?;
        pos += 1;
        if marker == 0x00 || marker == 0xd8 || marker == 0xd9 || (0xd0..=0xd7).contains(&marker) {
            return Err(invalid("Unexpected JPEG marker"));
        }
        let length_bytes = bytes
            .get(pos..pos + 2)
            .ok_or_else(|| invalid("Truncated marker length"))?;
        let length = u16::from_be_bytes([length_bytes[0], length_bytes[1]]) as usize;
        if length < 2 {
            return Err(invalid("Invalid marker length"));
        }
        let end = pos
            .checked_add(length)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| invalid("JPEG marker exceeds input"))?;
        let data = &bytes[pos + 2..end];
        pos = end;
        match marker {
            0xe0 if !jfif && sof.is_none() => {
                if data.len() != 14
                    || &data[..5] != b"JFIF\0"
                    || data[5] != 1
                    || data[6] > 2
                    || data[7] > 2
                    || data[8..10] == [0, 0]
                    || data[10..12] == [0, 0]
                    || data[12] != 0
                    || data[13] != 0
                {
                    return Err(invalid("Unsupported or ambiguous JFIF header"));
                }
                jfif = true;
            }
            0xdb if !data.is_empty() => dqt = true,
            0xc4 if !data.is_empty() => dht = true,
            0xdd if data.len() == 2 && data != [0, 0] && !restart => restart = true,
            0xc0 if sof.is_none() => {
                if data.len() != 15
                    || data[0] != 8
                    || data[5] != 3
                    || !matches!([data[6], data[9], data[12]], [1, 2, 3] | [0, 1, 2])
                {
                    return Err(invalid("Unsupported JPEG frame layout"));
                }
                let height = u16::from_be_bytes([data[1], data[2]]);
                let width = u16::from_be_bytes([data[3], data[4]]);
                if width == 0 || height == 0 {
                    return Err(invalid("Invalid JPEG dimensions"));
                }
                for offset in [6usize, 9, 12] {
                    let sampling = data[offset + 1];
                    if !(1..=4).contains(&(sampling >> 4))
                        || !(1..=4).contains(&(sampling & 15))
                        || data[offset + 2] > 3
                    {
                        return Err(invalid("Invalid JPEG sampling"));
                    }
                }
                sof = Some((width, height, data[6]));
            }
            0xda => {
                if !jfif
                    || !dqt
                    || !dht
                    || sof.is_none()
                    || data.len() != 10
                    || data[0] != 3
                    || data[1] != sof.unwrap().2
                    || data[3] != sof.unwrap().2 + 1
                    || data[5] != sof.unwrap().2 + 2
                    || data[7..] != [0, 63, 0]
                {
                    return Err(invalid("Unsupported JPEG scan"));
                }
                for selector in [data[2], data[4], data[6]] {
                    if selector >> 4 > 3 || selector & 15 > 3 {
                        return Err(invalid("Invalid JPEG entropy tables"));
                    }
                }
                let mut expected_restart = 0xd0u8;
                while pos < bytes.len() {
                    if bytes[pos] != 0xff {
                        pos += 1;
                        continue;
                    }
                    pos += 1;
                    while pos < bytes.len() && bytes[pos] == 0xff {
                        pos += 1;
                    }
                    let next = *bytes
                        .get(pos)
                        .ok_or_else(|| invalid("Truncated JPEG scan"))?;
                    pos += 1;
                    match next {
                        0x00 => {}
                        0xd0..=0xd7 if restart && next == expected_restart => {
                            expected_restart = 0xd0 + (expected_restart - 0xd0 + 1) % 8;
                        }
                        0xd9 if pos == bytes.len() => {
                            let (width, height, _) = sof.unwrap();
                            return Ok(JpegEvidence {
                                width,
                                height,
                                orientation: 1,
                                color: "JFIF YCbCr; primaries unspecified",
                            });
                        }
                        _ => return Err(invalid("Unsupported JPEG scan marker or trailing data")),
                    }
                }
                return Err(invalid("JPEG scan missing end marker"));
            }
            _ => return Err(invalid("Unsupported JPEG metadata, frame or marker")),
        }
    }
}

// Progressive JFIF only: marker evidence is not a substitute for the independent
// decode performed by the conversion pipeline. All APP metadata except JFIF is
// rejected until ICC and orientation can be independently preserved and verified.
fn inspect_progressive(bytes: &[u8]) -> io::Result<JpegEvidence> {
    let bad = || invalid("Unsupported or invalid progressive JPEG");
    if bytes.len() as u64 > MAX_BYTES || !bytes.starts_with(&[0xff, 0xd8]) {
        return Err(bad());
    }
    let (mut pos, mut jfif, mut frame, mut dqt, mut dht, mut scans, mut restart) =
        (2usize, false, None, false, false, 0usize, false);
    loop {
        if bytes.get(pos) != Some(&0xff) {
            return Err(bad());
        }
        while bytes.get(pos) == Some(&0xff) {
            pos += 1;
        }
        let marker = *bytes.get(pos).ok_or_else(bad)?;
        pos += 1;
        if marker == 0xd9 {
            if pos != bytes.len() || scans == 0 || !jfif {
                return Err(bad());
            }
            let (width, height, _) = frame.ok_or_else(bad)?;
            return Ok(JpegEvidence {
                width,
                height,
                orientation: 1,
                color: "JFIF YCbCr; primaries unspecified",
            });
        }
        let length_bytes = bytes.get(pos..pos + 2).ok_or_else(bad)?;
        let len = u16::from_be_bytes([length_bytes[0], length_bytes[1]]) as usize;
        if len < 2 {
            return Err(bad());
        }
        let end = pos
            .checked_add(len)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(bad)?;
        let data = &bytes[pos + 2..end];
        pos = end;
        match marker {
            0xe0 if !jfif && frame.is_none() => {
                if data.len() != 14
                    || &data[..5] != b"JFIF\0"
                    || data[5] != 1
                    || data[6] > 2
                    || data[7] > 2
                    || data[8..10] == [0, 0]
                    || data[10..12] == [0, 0]
                    || data[12] != 0
                    || data[13] != 0
                {
                    return Err(bad());
                }
                jfif = true;
            }
            0xdb if !data.is_empty() => dqt = true,
            0xc4 if !data.is_empty() => dht = true,
            0xdd if data.len() == 2 && data != [0, 0] && !restart => restart = true,
            0xc2 if frame.is_none() => {
                if data.len() != 15
                    || data[0] != 8
                    || data[5] != 3
                    || !matches!([data[6], data[9], data[12]], [1, 2, 3] | [0, 1, 2])
                {
                    return Err(bad());
                }
                let height = u16::from_be_bytes([data[1], data[2]]);
                let width = u16::from_be_bytes([data[3], data[4]]);
                if width == 0 || height == 0 {
                    return Err(bad());
                }
                for off in [6usize, 9, 12] {
                    let sample = data[off + 1];
                    if !(1..=4).contains(&(sample >> 4))
                        || !(1..=4).contains(&(sample & 15))
                        || data[off + 2] > 3
                    {
                        return Err(bad());
                    }
                }
                frame = Some((width, height, data[6]));
            }
            0xda => {
                if !jfif || frame.is_none() || !dqt || !dht || scans >= 128 || data.is_empty() {
                    return Err(bad());
                }
                let count = data[0] as usize;
                if !(1..=3).contains(&count) || data.len() != 1 + 2 * count + 3 {
                    return Err(bad());
                }
                let mut seen = 0u8;
                let base = frame.ok_or_else(bad)?.2;
                for i in 0..count {
                    let id = data[1 + 2 * i];
                    let sel = data[2 + 2 * i];
                    if !(base..base + 3).contains(&id)
                        || seen & (1 << (id - base)) != 0
                        || sel >> 4 > 3
                        || sel & 15 > 3
                    {
                        return Err(bad());
                    }
                    seen |= 1 << (id - base);
                }
                let ss = data[1 + 2 * count];
                let se = data[2 + 2 * count];
                let ah = data[3 + 2 * count];
                if ss > se
                    || se > 63
                    || (ss == 0 && se != 0)
                    || (ss != 0 && count != 1)
                    || ah >> 4 > 13
                    || ah & 15 > 13
                {
                    return Err(bad());
                }
                scans += 1;
                let mut found = false;
                while pos < bytes.len() {
                    if bytes[pos] != 0xff {
                        pos += 1;
                        continue;
                    }
                    let marker_start = pos;
                    pos += 1;
                    while bytes.get(pos) == Some(&0xff) {
                        pos += 1;
                    }
                    let next = *bytes.get(pos).ok_or_else(bad)?;
                    pos += 1;
                    match next {
                        0x00 => {}
                        0xd0..=0xd7 if restart => {}
                        _ => {
                            pos = marker_start;
                            found = true;
                            break;
                        }
                    }
                }
                if !found {
                    return Err(bad());
                }
            }
            _ => return Err(bad()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn segment(out: &mut Vec<u8>, marker: u8, data: &[u8]) {
        out.extend([0xff, marker]);
        out.extend(((data.len() + 2) as u16).to_be_bytes());
        out.extend(data);
    }
    fn marker_fixture() -> Vec<u8> {
        let mut bytes = vec![0xff, 0xd8];
        segment(&mut bytes, 0xe0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        segment(&mut bytes, 0xdb, &[0; 65]);
        segment(&mut bytes, 0xc4, &[0; 17]);
        segment(
            &mut bytes,
            0xc0,
            &[8, 0, 2, 0, 3, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0],
        );
        segment(&mut bytes, 0xda, &[3, 1, 0, 2, 0, 3, 0, 0, 63, 0]);
        bytes.extend([0x31, 0xff, 0x00, 0x22, 0xff, 0xd9]);
        bytes
    }
    #[test]
    fn accepts_restricted_marker_evidence_without_claiming_srgb() {
        let info = inspect_bytes(&marker_fixture()).unwrap();
        assert_eq!(
            info,
            JpegEvidence {
                width: 3,
                height: 2,
                orientation: 1,
                color: "JFIF YCbCr; primaries unspecified"
            }
        );
    }
    #[test]
    fn rejects_metadata_progressive_multiscan_and_truncation() {
        let valid = marker_fixture();
        for marker in [0xe1, 0xe2, 0xed, 0xee, 0xfe] {
            let mut changed = valid.clone();
            changed.splice(2..2, [0xff, marker, 0, 2]);
            assert!(inspect_bytes(&changed).is_err());
        }
        let mut progressive = valid.clone();
        let index = progressive
            .windows(2)
            .position(|v| v == [0xff, 0xc0])
            .unwrap();
        progressive[index + 1] = 0xc2;
        assert!(inspect_bytes(&progressive).is_err());
        let mut extra_scan = valid.clone();
        let end = extra_scan.len();
        extra_scan.splice(end - 2..end, [0xff, 0xda, 0, 2, 0xff, 0xd9]);
        assert!(inspect_bytes(&extra_scan).is_err());
        let mut truncated = valid.clone();
        truncated.pop();
        assert!(inspect_bytes(&truncated).is_err());
        let mut thumbnail = valid.clone();
        thumbnail[19] = 1;
        assert!(inspect_bytes(&thumbnail).is_err());
        let mut trailing = valid.clone();
        trailing.push(0);
        assert!(inspect_bytes(&trailing).is_err());
    }
    #[test]
    fn bounds_and_bad_lengths_are_rejected() {
        let mut bad = marker_fixture();
        bad[4] = 0;
        bad[5] = 1;
        assert!(inspect_bytes(&bad).is_err());
        assert!(inspect_bytes(&vec![0; MAX_BYTES as usize + 1]).is_err());
    }
    #[test]
    fn progressive_jfif_accepts_zero_based_component_ids() {
        let mut data = marker_fixture();
        let sof = data.windows(2).position(|v| v == [0xff, 0xc0]).unwrap();
        data[sof + 1] = 0xc2;
        data[sof + 10] = 0;
        data[sof + 13] = 1;
        data[sof + 16] = 2;
        let scan = data.windows(2).position(|v| v == [0xff, 0xda]).unwrap();
        data[scan + 5] = 0;
        data[scan + 7] = 1;
        data[scan + 9] = 2;
        data[scan + 12] = 0;
        assert_eq!((inspect_lossy_bytes(&data).unwrap().width, inspect_lossy_bytes(&data).unwrap().height), (3, 2));
        data[scan + 9] = 3;
        assert!(inspect_lossy_bytes(&data).is_err());
    }
    #[test]
    fn baseline_jfif_accepts_zero_based_component_ids() {
        let mut data = marker_fixture();
        let sof = data.windows(2).position(|v| v == [0xff, 0xc0]).unwrap();
        data[sof + 10] = 0;
        data[sof + 13] = 1;
        data[sof + 16] = 2;
        let scan = data.windows(2).position(|v| v == [0xff, 0xda]).unwrap();
        data[scan + 5] = 0;
        data[scan + 7] = 1;
        data[scan + 9] = 2;
        assert!(inspect_lossy_bytes(&data).is_ok());
        data[scan + 9] = 3;
        assert!(inspect_lossy_bytes(&data).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn identifies_real_baseline_jpeg_without_touching_it() {
        let magick = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/imagemagick/magick.exe");
        if !magick.is_file() {
            return;
        }
        let root =
            std::env::temp_dir().join(format!("jxl-jpeg-inspection-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("input.jpg");
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "4x3".into(),
                "xc:red".into(),
                "-interlace".into(),
                "none".into(),
                source.as_os_str().into(),
            ],
            &std::sync::atomic::AtomicBool::new(false),
            std::time::Duration::from_secs(30),
        )
        .unwrap();
        let original = std::fs::read(&source).unwrap();
        let result = inspect(&source).unwrap();
        assert_eq!((result.width, result.height), (4, 3));
        assert_eq!(std::fs::read(&source).unwrap(), original);
        std::fs::remove_dir_all(root).unwrap();
    }
}
