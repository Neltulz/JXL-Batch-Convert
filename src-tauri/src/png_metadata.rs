//! Bounded PNG color metadata inspection without reading compressed pixels.
//! This is not an integrity check: independent decoding and identity checks
//! are required before relying on the source or taking any file action.
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, PartialEq, Eq)]
pub struct PngMetadata {
    pub depth: u8,
    pub primaries: Option<u8>,
    pub transfer: Option<u8>,
    pub has_icc: bool,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "PNG inspection cancelled",
        ))
    } else {
        Ok(())
    }
}

pub fn inspect(path: &Path, cancel: &AtomicBool) -> io::Result<PngMetadata> {
    check_cancel(cancel)?;
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut header = [0; 33];
    file.read_exact(&mut header)?;
    if header[..8] != [137, 80, 78, 71, 13, 10, 26, 10]
        || header[8..12] != [0, 0, 0, 13]
        || &header[12..16] != b"IHDR"
    {
        return Err(invalid("Invalid PNG header"));
    }
    let mut result = PngMetadata {
        depth: header[24],
        primaries: None,
        transfer: None,
        has_icc: false,
    };
    let mut position = 8u64;
    let mut cicp_seen = false;
    for _ in 0..10_000 {
        check_cancel(cancel)?;
        file.seek(SeekFrom::Start(position))?;
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk)?;
        let length = u32::from_be_bytes(chunk[..4].try_into().unwrap()) as u64;
        let end = position
            .checked_add(length)
            .and_then(|n| n.checked_add(12))
            .filter(|n| *n <= size)
            .ok_or_else(|| invalid("Truncated PNG chunk"))?;
        match &chunk[4..] {
            b"IDAT" | b"IEND" => return Ok(result),
            b"iCCP" => result.has_icc = true,
            b"cICP" => {
                if cicp_seen || length != 4 {
                    return Err(invalid("Invalid or duplicate PNG CICP metadata"));
                }
                let mut color = [0; 4];
                file.read_exact(&mut color)?;
                if color[2] != 0 || color[3] != 1 {
                    return Err(invalid("Expected full-range RGB PNG metadata"));
                }
                result.primaries = Some(color[0]);
                result.transfer = Some(color[1]);
                cicp_seen = true;
            }
            _ => (),
        }
        position = end;
    }
    Err(invalid("Too many PNG metadata chunks"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("jxl-png-metadata-{}.png", uuid::Uuid::new_v4()))
    }
    fn chunk(name: &[u8; 4], bytes: &[u8], out: &mut Vec<u8>) {
        out.extend((bytes.len() as u32).to_be_bytes());
        out.extend(name);
        out.extend(bytes);
        out.extend([0; 4]);
    }
    fn fixture() -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = [0; 13];
        ihdr[8] = 16;
        chunk(b"IHDR", &ihdr, &mut v);
        v
    }
    #[test]
    fn reads_hdr_metadata_without_touching_source() {
        let p = path();
        let mut bytes = fixture();
        chunk(b"cICP", &[9, 16, 0, 1], &mut bytes);
        chunk(b"IDAT", &[], &mut bytes);
        fs::write(&p, &bytes).unwrap();
        let m = inspect(&p, &AtomicBool::new(false)).unwrap();
        assert_eq!(
            m,
            PngMetadata {
                depth: 16,
                primaries: Some(9),
                transfer: Some(16),
                has_icc: false
            }
        );
        assert_eq!(fs::read(&p).unwrap(), bytes);
        fs::remove_file(p).unwrap();
    }
    #[test]
    fn rejects_duplicate_cicp_and_truncation() {
        let p = path();
        let mut bytes = fixture();
        chunk(b"cICP", &[9, 16, 0, 1], &mut bytes);
        chunk(b"cICP", &[9, 16, 0, 1], &mut bytes);
        chunk(b"IDAT", &[], &mut bytes);
        fs::write(&p, &bytes).unwrap();
        assert!(inspect(&p, &AtomicBool::new(false)).is_err());
        let mut truncated = fixture();
        chunk(b"IDAT", &[], &mut truncated);
        fs::write(&p, &truncated[..truncated.len() - 1]).unwrap();
        assert!(inspect(&p, &AtomicBool::new(false)).is_err());
        fs::remove_file(p).unwrap();
    }
    #[test]
    fn respects_precancellation() {
        assert_eq!(
            inspect(Path::new("missing"), &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }
}
