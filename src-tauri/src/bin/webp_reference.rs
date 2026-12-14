//! Isolated WebP sample decoder. Callers must impose an OS process memory cap.
//! Only narrowly structured untagged still images under an explicit sRGB
//! assumption are accepted. Binary RGB/RGBA goes to stdout and metadata to stderr.
use std::{
    env,
    fs::File,
    io::{self, Cursor, Read, Write},
    path::Path,
};

const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_RGB: usize = 16 * 1024 * 1024;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Unsupported or invalid WebP")
}

fn simple_container(data: &[u8]) -> io::Result<()> {
    if data.len() < 20 || &data[..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return Err(invalid());
    }
    let riff = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
    if riff.checked_add(8) != Some(data.len()) {
        return Err(invalid());
    }
    let mut chunks = Vec::new();
    let mut offset = 12usize;
    while offset < data.len() {
        let header = data.get(offset..offset + 8).ok_or_else(invalid)?;
        let len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let start = offset + 8;
        let end = start.checked_add(len).ok_or_else(invalid)?;
        let next = end.checked_add(len & 1).ok_or_else(invalid)?;
        if next > data.len() || (len & 1 != 0 && data[end] != 0) {
            return Err(invalid());
        }
        chunks.push((&header[..4], &data[start..end]));
        if chunks.len() > 3 {
            return Err(invalid());
        }
        offset = next;
    }
    match chunks.as_slice() {
        [(b"VP8 " | b"VP8L", _)] => (),
        [(b"VP8X", flags), (b"VP8L", _)] | [(b"VP8X", flags), (b"ALPH", _), (b"VP8 ", _)]
            if flags.len() == 10 && flags[0] == 0x10 && flags[1..4] == [0, 0, 0] =>
        {
            ()
        }
        _ => return Err(invalid()),
    }
    Ok(())
}

fn run() -> io::Result<()> {
    let args: Vec<_> = env::args_os().collect();
    if args.len() != 3 || args[2] != "--assume-srgb" || !Path::new(&args[1]).is_absolute() {
        return Err(invalid());
    }
    let file = File::open(&args[1])?;
    if file.metadata()?.len() > MAX_FILE {
        return Err(invalid());
    }
    let mut data = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_FILE {
        return Err(invalid());
    }
    simple_container(&data)?;
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(data)).map_err(|_| invalid())?;
    decoder.set_memory_limit(128 * 1024 * 1024);
    let (width, height) = decoder.dimensions();
    let size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(if decoder.has_alpha() { 4 } else { 3 }))
        .ok_or_else(invalid)?;
    if width == 0
        || height == 0
        || width > 8192
        || height > 8192
        || size > MAX_RGB
        || decoder.is_animated()
        || decoder.output_buffer_size() != Some(size)
    {
        return Err(invalid());
    }
    let mut rgb = vec![0; size];
    decoder.read_image(&mut rgb).map_err(|_| invalid())?;
    io::stdout().lock().write_all(&rgb)?;
    eprintln!(
        "{{\"width\":{width},\"height\":{height},\"alpha\":{}}}",
        decoder.has_alpha()
    );
    Ok(())
}
fn main() {
    if run().is_err() {
        eprintln!("Unsupported or invalid WebP");
        std::process::exit(1);
    }
}
