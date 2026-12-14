//! Bounded ICC extraction and exact JXL profile comparison.
use crate::{process_runner::run_tool, source_identity::SourceSnapshot};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::AtomicBool,
    time::Instant,
};
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub const MAX_ICC: u64 = 16 * 1024 * 1024;

pub fn validate_icc(profile: &[u8]) -> io::Result<()> {
    if profile.len() < 128
        || profile.len() as u64 > MAX_ICC
        || u32::from_be_bytes(profile[..4].try_into().unwrap()) as usize != profile.len()
        || &profile[36..40] != b"acsp"
    {
        return Err(invalid("Invalid or oversized ICC profile"));
    }
    Ok(())
}

/// Extract the exact profile from a PNG iCCP chunk without loading image data.
pub fn png_icc(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut signature = [0u8; 8];
    file.read_exact(&mut signature)?;
    if signature != *b"\x89PNG\r\n\x1a\n" {
        return Err(invalid("Invalid intermediate PNG"));
    }
    let mut result = None;
    let mut after_data = false;
    let mut ended = false;
    for _ in 0..100_000 {
        if file.stream_position()? == size {
            break;
        }
        let mut header = [0u8; 8];
        file.read_exact(&mut header)?;
        let length = u32::from_be_bytes(header[..4].try_into().unwrap()) as u64;
        if file
            .stream_position()?
            .checked_add(length)
            .and_then(|v| v.checked_add(4))
            .is_none_or(|end| end > size)
        {
            return Err(invalid("Truncated PNG chunk"));
        }
        match &header[4..] {
            b"iCCP" => {
                if result.is_some() || after_data || length == 0 || length > MAX_ICC {
                    return Err(invalid("Invalid PNG ICC chunk"));
                }
                let mut compressed = vec![0; length as usize];
                file.read_exact(&mut compressed)?;
                let separator = compressed
                    .iter()
                    .position(|b| *b == 0)
                    .filter(|n| (1..=79).contains(n))
                    .ok_or_else(|| invalid("Invalid PNG ICC name"))?;
                if compressed.get(separator + 1) != Some(&0) {
                    return Err(invalid("Unsupported PNG ICC compression"));
                }
                let payload = compressed
                    .get(separator + 2..)
                    .ok_or_else(|| invalid("Missing PNG ICC payload"))?;
                let mut decoder = flate2::read::ZlibDecoder::new(payload);
                let mut profile = Vec::new();
                (&mut decoder).take(MAX_ICC + 1).read_to_end(&mut profile)?;
                if decoder.total_in() != payload.len() as u64 {
                    return Err(invalid("Trailing or incomplete PNG ICC data"));
                }
                validate_icc(&profile)?;
                result = Some(profile);
            }
            b"IDAT" => {
                after_data = true;
                file.seek(SeekFrom::Current(length as i64))?;
            }
            b"IEND" => {
                if length != 0 {
                    return Err(invalid("Invalid PNG end chunk"));
                }
                ended = true;
            }
            _ => {
                file.seek(SeekFrom::Current(length as i64))?;
            }
        }
        file.seek(SeekFrom::Current(4))?;
        if ended {
            if file.stream_position()? != size {
                return Err(invalid("Trailing PNG data"));
            }
            break;
        }
    }
    if !ended {
        return Err(invalid("Incomplete PNG profile"));
    }
    result.ok_or_else(|| invalid("Intermediate PNG is missing its ICC profile"))
}

/// Compare exact profile bytes against the original ICC exported by djxl.
/// Scratch is retained; caller must independently recheck source and output.
pub fn verify_jxl_profile(
    expected: &[u8],
    output: &Path,
    decoder: &Path,
    scratch_root: &Path,
    cancel: &AtomicBool,
    deadline: Instant,
) -> io::Result<()> {
    validate_icc(expected)?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "ICC verification timed out",
        ));
    }
    let scratch = scratch_root.join(format!("jxl-icc-verify-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&scratch)?;
    let path = scratch.join("original.icc");
    let mut arg = OsString::from("--orig_icc_out=");
    arg.push(&path);
    run_tool(
        decoder,
        &[
            output.as_os_str().into(),
            "-".into(),
            "--output_format=ppm".into(),
            "--num_threads=1".into(),
            arg,
        ],
        cancel,
        remaining,
    )
    .map_err(io::Error::other)?;
    let identity = SourceSnapshot::capture(&path, cancel)?;
    if identity.identity.size > MAX_ICC {
        return Err(invalid("Extracted JPEG XL profile is too large"));
    }
    let mut extracted = Vec::new();
    File::open(&path)?
        .take(MAX_ICC + 1)
        .read_to_end(&mut extracted)?;
    validate_icc(&extracted)?;
    identity.assert_unchanged(cancel)?;
    if expected != extracted {
        return Err(invalid("Source and JPEG XL ICC profiles do not match"));
    }
    Ok(())
}
