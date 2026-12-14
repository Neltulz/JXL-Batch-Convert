//! Conservative identification of PNG/JPEG files without color declarations.
//! A positive result is advisory and never authorizes original-file actions.
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

fn read_at(file: &mut File, pos: u64, length: usize, size: u64) -> io::Result<Option<Vec<u8>>> {
    if pos.checked_add(length as u64).is_none_or(|end| end > size) {
        return Ok(None);
    }
    let mut bytes = vec![0; length];
    file.seek(SeekFrom::Start(pos))?;
    file.read_exact(&mut bytes)?;
    Ok(Some(bytes))
}

pub fn is_candidate(path: &Path) -> bool {
    inspect(path).unwrap_or(false)
}

fn inspect(path: &Path) -> io::Result<bool> {
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !["png", "jpg", "jpeg", "jpe", "jfif"].contains(&ext.as_str()) {
        return Ok(false);
    }
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if ext == "png" {
        if read_at(&mut file, 0, 8, size)?.as_deref() != Some(b"\x89PNG\r\n\x1a\n") {
            return Ok(false);
        }
        let mut pos = 8u64;
        let mut image_data = false;
        for count in 0..65_536 {
            let Some(head) = read_at(&mut file, pos, 8, size)? else {
                return Ok(false);
            };
            let length = u32::from_be_bytes(head[..4].try_into().unwrap()) as u64;
            let kind = &head[4..];
            let Some(end) = pos
                .checked_add(length)
                .and_then(|n| n.checked_add(12))
                .filter(|n| *n <= size)
            else {
                return Ok(false);
            };
            if !kind.iter().all(u8::is_ascii_alphabetic)
                || (count == 0 && (kind != b"IHDR" || length != 13))
            {
                return Ok(false);
            }
            if [
                b"sRGB", b"gAMA", b"cHRM", b"iCCP", b"cICP", b"mDCV", b"cLLI", b"eXIf", b"acTL",
            ]
            .iter()
            .any(|v| kind == *v)
            {
                return Ok(false);
            }
            if kind == b"IDAT" {
                image_data = true;
            }
            if kind == b"IEND" {
                return Ok(length == 0 && image_data && end == size);
            }
            pos = end;
        }
        return Ok(false);
    }
    if read_at(&mut file, 0, 2, size)?.as_deref() != Some(&[0xff, 0xd8]) {
        return Ok(false);
    }
    let mut pos = 2u64;
    let mut jfif = false;
    for _ in 0..4096 {
        let Some(marker) = read_at(&mut file, pos, 2, size)? else {
            return Ok(false);
        };
        if marker[0] != 0xff || marker[1] == 0 || marker[1] == 0xff {
            return Ok(false);
        }
        pos += 2;
        if marker[1] == 0xda {
            return Ok(jfif);
        }
        if marker[1] == 0xd9 || marker[1] == 1 || (0xd0..=0xd7).contains(&marker[1]) {
            return Ok(false);
        }
        let Some(value) = read_at(&mut file, pos, 2, size)? else {
            return Ok(false);
        };
        let length = u16::from_be_bytes(value.try_into().unwrap()) as u64;
        if length < 2 || pos.checked_add(length).is_none_or(|end| end > size) {
            return Ok(false);
        }
        if marker[1] == 0xe0 {
            if length < 7
                || jfif
                || read_at(&mut file, pos + 2, 5, size)?.as_deref() != Some(b"JFIF\0")
            {
                return Ok(false);
            }
            jfif = true;
        } else if (0xe1..=0xef).contains(&marker[1]) {
            return Ok(false);
        }
        pos += length;
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn path(ext: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("jxl-untagged-{}.{}", uuid::Uuid::new_v4(), ext))
    }
    fn chunk(kind: &[u8; 4], data: &[u8], out: &mut Vec<u8>) {
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(kind);
        out.extend(data);
        out.extend([0; 4]);
    }
    #[test]
    fn untagged_png_is_candidate_but_tagged_or_truncated_is_not() {
        let p = path("png");
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(b"IHDR", &[0; 13], &mut bytes);
        chunk(b"IDAT", &[], &mut bytes);
        chunk(b"IEND", &[], &mut bytes);
        fs::write(&p, &bytes).unwrap();
        assert!(is_candidate(&p));
        let mut tagged = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(b"IHDR", &[0; 13], &mut tagged);
        chunk(b"sRGB", &[0], &mut tagged);
        chunk(b"IDAT", &[], &mut tagged);
        chunk(b"IEND", &[], &mut tagged);
        fs::write(&p, &tagged).unwrap();
        assert!(!is_candidate(&p));
        fs::write(&p, &bytes[..bytes.len() - 1]).unwrap();
        assert!(!is_candidate(&p));
        fs::remove_file(p).unwrap();
    }
    #[test]
    fn jpeg_requires_jfif_and_rejects_exif() {
        let p = path("jpg");
        let bytes = [
            0xff, 0xd8, 0xff, 0xe0, 0, 7, b'J', b'F', b'I', b'F', 0, 0xff, 0xda,
        ];
        fs::write(&p, bytes).unwrap();
        assert!(is_candidate(&p));
        let mut tagged = bytes.to_vec();
        tagged.splice(11..11, [0xff, 0xe1, 0, 2]);
        fs::write(&p, tagged).unwrap();
        assert!(!is_candidate(&p));
        fs::remove_file(p).unwrap();
    }
}
