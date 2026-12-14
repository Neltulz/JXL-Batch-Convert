//! Bounded JPEG frame-header metadata. This is not image validation.
use std::io::{self, Read};

pub struct JpegFrame {
    pub width: u16,
    pub height: u16,
    pub depth: u8,
    pub channels: u8,
}

pub fn inspect(mut input: impl Read) -> io::Result<JpegFrame> {
    let mut bytes = Vec::new();
    input
        .by_ref()
        .take(4 * 1024 * 1024)
        .read_to_end(&mut bytes)?;
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid or unsupported JPEG frame header",
        )
    };
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return Err(invalid());
    }
    let mut i = 2;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xff {
            return Err(invalid());
        }
        while bytes.get(i) == Some(&0xff) {
            i += 1;
        }
        let marker = *bytes.get(i).ok_or_else(invalid)?;
        i += 1;
        if marker == 0xda || marker == 0xd9 || marker == 0 || marker == 0xd8 {
            return Err(invalid());
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        let length =
            u16::from_be_bytes(bytes.get(i..i + 2).ok_or_else(invalid)?.try_into().unwrap())
                as usize;
        if length < 2 {
            return Err(invalid());
        }
        let end = i
            .checked_add(length)
            .filter(|v| *v <= bytes.len())
            .ok_or_else(invalid)?;
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            let data = bytes.get(i + 2..end).ok_or_else(invalid)?;
            if data.len() < 6 {
                return Err(invalid());
            }
            let depth = data[0];
            let height = u16::from_be_bytes([data[1], data[2]]);
            let width = u16::from_be_bytes([data[3], data[4]]);
            let channels = data[5];
            if width == 0
                || height == 0
                || !(2..=16).contains(&depth)
                || channels == 0
                || data.len() != 6 + 3 * channels as usize
            {
                return Err(invalid());
            }
            return Ok(JpegFrame {
                width,
                height,
                depth,
                channels,
            });
        }
        i = end;
    }
    Err(invalid())
}
