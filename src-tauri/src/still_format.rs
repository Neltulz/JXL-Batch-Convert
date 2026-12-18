//! Explicit coder selection. Never let a renamed image select an arbitrary delegate.
pub const MAX_SAMPLE_BYTES: usize = 64 * 1024 * 1024 * 8;
pub fn coder(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "ico" => "ICO",
        "dib" => "DIB",
        "psd" => "PSD",
        "psb" => "PSB",
        "jp2" => "JP2",
        "j2k" | "j2c" | "jpc" => "J2K",
        "pnm" | "ppm" | "pgm" | "pbm" | "pam" => "PNM",
        _ => return None,
    })
}

#[cfg(windows)]
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

/// Inspect the source representation before ImageMagick can normalize floating
/// point samples, extra channels, or multiple codestreams to ordinary RGB.
#[cfg(windows)]
pub fn validate(
    path: &Path,
    extension: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> io::Result<(u32, u32)> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut bytes = vec![0; size.min(65536) as usize];
    file.read_exact(&mut bytes)?;
    let b = bytes.as_slice();
    let unsupported = || {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "Unsupported raster header, precision, color or channel layout",
        )
    };
    let mut stream_header = b;
    let valid = match extension {
        "ico" | "dib" => {
            return bitmap_dimensions(b, size, extension == "ico").ok_or_else(unsupported)
        }
        "psd" | "psb" => {
            let version = if extension == "psd" { 1 } else { 2 };
            b.len() >= 34
                && b.starts_with(b"8BPS")
                && b[4..6] == [0, version]
                && matches!(&b[22..24], [0, 8 | 16])
                && matches!(
                    (&b[24..26], &b[12..14]),
                    ([0, 3], [0, 3 | 4]) | ([0, 1], [0, 1 | 2])
                )
                && has_composite(&mut file, b, size, version)?
        }
        "jp2" | "j2k" | "jpc" | "j2c" => {
            let (stream, expected) = if extension == "jp2" {
                jp2_stream(b, size).ok_or_else(unsupported)?
            } else {
                (b, None)
            };
            stream_header = stream;
            valid_codestream(stream, expected)
                && single_codestream(&mut file, (b.len() - stream.len()) as u64, size, cancel)?
        }
        "ppm" | "pbm" | "pgm" | "pam" | "pnm" => {
            b.len() >= 3
                && b[0] == b'P'
                && b[2].is_ascii_whitespace()
                && match (b[1], extension) {
                    (b'1' | b'4', "pbm" | "pnm")
                    | (b'2' | b'5', "pgm" | "pnm")
                    | (b'3' | b'6', "ppm" | "pnm") => true,
                    (b'7', "pam" | "pnm") => valid_pam(b),
                    _ => false,
                }
        }
        _ => false,
    };
    if !valid {
        return Err(unsupported());
    }
    let number =
        |offset: usize| u32::from_be_bytes(stream_header[offset..offset + 4].try_into().unwrap());
    match extension {
        "psd" | "psb" => Ok((number(18), number(14))),
        "jp2" | "j2k" | "jpc" | "j2c" => Ok((
            number(8).checked_sub(number(16)).ok_or_else(unsupported)?,
            number(12).checked_sub(number(20)).ok_or_else(unsupported)?,
        )),
        _ => portable_dimensions(b).ok_or_else(unsupported),
    }
}

#[cfg(windows)]
fn portable_dimensions(b: &[u8]) -> Option<(u32, u32)> {
    let mut words = b[2..]
        .split(|&v| v == b'\n')
        .flat_map(|line| {
            line.split(|&v| v == b'#')
                .next()
                .unwrap()
                .split(u8::is_ascii_whitespace)
        })
        .filter(|word| !word.is_empty());
    let number = |word: &[u8]| std::str::from_utf8(word).ok()?.parse::<u32>().ok();
    if b[1] != b'7' {
        return Some((number(words.next()?)?, number(words.next()?)?));
    }
    let (mut width, mut height) = (None, None);
    while let Some(key) = words.next() {
        match key {
            b"WIDTH" if width.is_none() => width = Some(number(words.next()?)?),
            b"HEIGHT" if height.is_none() => height = Some(number(words.next()?)?),
            b"ENDHDR" => return Some((width?, height?)),
            b"DEPTH" | b"MAXVAL" | b"TUPLTYPE" => {
                words.next()?;
            }
            _ => return None,
        }
    }
    None
}

// Only packed, uncompressed BITMAPINFOHEADER data. Icons must contain
// exactly one 32-bit bitmap followed by its DWORD-aligned AND mask.
#[cfg(windows)]
fn bitmap_dimensions(mut b: &[u8], size: u64, icon: bool) -> Option<(u32, u32)> {
    let le = |s: &[u8]| u32::from_le_bytes(s.try_into().unwrap());
    let entry = b;
    if icon {
        if b.len() < 22
            || b[..6] != [0, 0, 1, 0, 1, 0]
            || b[8..14] != [0, 0, 1, 0, 32, 0]
            || le(&b[14..18]) as u64 + 22 != size
            || le(&b[18..22]) != 22
        {
            return None;
        }
        b = &b[22..];
    }
    let bits = if icon { 32 } else { 24 };
    if b.len() < 40
        || le(&b[..4]) != 40
        || b[12..16] != [1, 0, bits, 0]
        || le(&b[16..20]) != 0
        || le(&b[32..36]) != 0
    {
        return None;
    }
    let w = le(&b[4..8]);
    let mut h = le(&b[8..12]);
    if w == 0 || h == 0 || w > i32::MAX as u32 || h > i32::MAX as u32 {
        return None;
    }
    let mut expected = 40;
    if icon {
        let dimension = |v: u8| if v == 0 { 256 } else { v as u32 };
        if w != dimension(entry[6]) || h != dimension(entry[7]) * 2 {
            return None;
        }
        h /= 2;
        expected += 22 + u64::from(w.div_ceil(32) * 4 * h);
    }
    let stride = (u64::from(w) * u64::from(bits)).div_ceil(32) * 4;
    (expected + stride * u64::from(h) == size).then_some((w, h))
}

#[cfg(windows)]
fn valid_pam(bytes: &[u8]) -> bool {
    let mut depth = None;
    let mut tuple = None;
    for raw in bytes.split(|&b| b == b'\n').skip(1) {
        let Ok(line) = std::str::from_utf8(raw) else {
            return false;
        };
        let mut fields = line.split('#').next().unwrap_or("").split_whitespace();
        match fields.next() {
            Some("DEPTH") if depth.is_none() => depth = fields.next(),
            Some("TUPLTYPE") if tuple.is_none() => tuple = fields.next(),
            Some("WIDTH" | "HEIGHT" | "MAXVAL") => {
                fields.next();
            }
            Some("ENDHDR") => {
                return matches!(
                    (depth, tuple),
                    (Some("1"), Some("GRAYSCALE" | "BLACKANDWHITE"))
                        | (Some("2"), Some("GRAYSCALE_ALPHA" | "BLACKANDWHITE_ALPHA"))
                        | (Some("3"), Some("RGB"))
                        | (Some("4"), Some("RGB_ALPHA"))
                )
            }
            None => continue,
            _ => return false,
        }
        if fields.next().is_some() {
            return false;
        }
    }
    false
}

#[cfg(windows)]
fn valid_codestream(b: &[u8], expected: Option<u8>) -> bool {
    if b.len() < 45 || !b.starts_with(&[0xff, 0x4f, 0xff, 0x51]) || b[40] != 0 {
        return false;
    }
    let n = b[41];
    if !matches!(n, 1 | 3) || expected.is_some_and(|v| v != n) || b.len() < 42 + 3 * n as usize {
        return false;
    }
    let precision = b[42];
    // SIZ contains unsigned precision minus one and per-component sampling.
    precision <= 15
        && b[42..42 + 3 * n as usize]
            .chunks_exact(3)
            .all(|c| c == [precision, 1, 1])
}

/// Accept a baseline JP2 with one enumerated sRGB/gray color description,
/// no palette or channel remapping, and one final contiguous codestream.
#[cfg(windows)]
fn jp2_stream(b: &[u8], size: u64) -> Option<(&[u8], Option<u8>)> {
    fn take_box<'a>(data: &mut &'a [u8], tag: &[u8]) -> Option<&'a [u8]> {
        let len = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
        if data.get(4..8)? != tag {
            return None;
        }
        let body = data.get(8..len)?;
        *data = data.get(len..)?;
        Some(body)
    }
    let mut rest = b;
    if take_box(&mut rest, b"jP  ")? != b"\r\n\x87\n"
        || !take_box(&mut rest, b"ftyp")?.starts_with(b"jp2 ")
    {
        return None;
    }
    let mut header = take_box(&mut rest, b"jp2h")?;
    let info = take_box(&mut header, b"ihdr")?;
    let color = take_box(&mut header, b"colr")?;
    let channels = match color {
        [1, 0, 0, 0, 0, 0, 16] => 3,
        [1, 0, 0, 0, 0, 0, 17] => 1,
        _ => return None,
    };
    if !header.is_empty()
        || info.len() != 14
        || info[8..10] != [0, channels]
        || rest.get(4..8)? != b"jp2c"
    {
        return None;
    }
    let len = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as u64;
    if len != 0 && len + (b.len() - rest.len()) as u64 != size {
        return None;
    }
    let stream = rest.get(8..)?;
    if info[10] != *stream.get(42)? || info[11] != 7 {
        return None;
    }
    Some((stream, Some(channels)))
}

/// Photoshop's Version Info resource can explicitly say that the merged
/// image is a placeholder. Never substitute a rendered layer in that case.
#[cfg(windows)]
fn has_composite(file: &mut File, header: &[u8], size: u64, version: u8) -> io::Result<bool> {
    fn read_at<const N: usize>(file: &mut File, pos: u64) -> io::Result<[u8; N]> {
        file.seek(SeekFrom::Start(pos))?;
        let mut bytes = [0; N];
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    }
    let resources = 30 + u32::from_be_bytes(header[26..30].try_into().unwrap()) as u64;
    let mut pos = resources + 4;
    let end = pos + u32::from_be_bytes(read_at(file, resources)?) as u64;
    if end > size {
        return Ok(false);
    }
    for _ in 0..4096 {
        if pos == end {
            let (offset, layers) = if version == 1 {
                (4, u32::from_be_bytes(read_at(file, end)?) as u64)
            } else {
                (8, u64::from_be_bytes(read_at(file, end)?))
            };
            return Ok(layers < size.saturating_sub(end + offset + 2));
        }
        if pos + 12 > end {
            return Ok(false);
        }
        let entry = read_at::<7>(file, pos)?;
        if &entry[..4] != b"8BIM" {
            return Ok(false);
        }
        let len_pos = pos + 6 + (1 + entry[6] as u64).next_multiple_of(2);
        let len = u32::from_be_bytes(read_at(file, len_pos)?) as u64;
        if entry[4..6] == [0x04, 0x21] && (len < 5 || read_at::<5>(file, len_pos + 4)?[4] != 1) {
            return Ok(false);
        }
        pos = len_pos + 4 + len.next_multiple_of(2);
    }
    Ok(false)
}

/// The OpenJPEG reader stops at EOC, even when more images follow it.
/// Refuse an early end marker instead of silently publishing the first image.
#[cfg(windows)]
fn single_codestream(
    file: &mut File,
    mut pos: u64,
    size: u64,
    cancel: &std::sync::atomic::AtomicBool,
) -> io::Result<bool> {
    file.seek(SeekFrom::Start(pos))?;
    let mut block = [0; 65536];
    let mut previous_ff = false;
    loop {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Raster inspection cancelled",
            ));
        }
        let n = file.read(&mut block)?;
        if n == 0 {
            return Ok(false);
        }
        if previous_ff && block[0] == 0xd9 {
            return Ok(pos + 1 == size);
        }
        if let Some(i) = block[..n].windows(2).position(|w| w == [0xff, 0xd9]) {
            return Ok(pos + i as u64 + 2 == size);
        }
        previous_ff = block[n - 1] == 0xff;
        pos += n as u64;
    }
}
