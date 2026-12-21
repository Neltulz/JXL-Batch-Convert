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
const MAX_RGB: usize = 48 * 1024 * 1024;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Unsupported or invalid WebP")
}

fn unsupported(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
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
        if &header[..4] == b"VP8X" && len == 10 && data[start] & 0x02 != 0 {
            return Err(unsupported("Animated WebP conversion is not yet supported"));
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
    let animation = args.len() == 4 && args[3] == "--animation";
    if !(args.len() == 3 || animation) || args[2] != "--assume-srgb" || !Path::new(&args[1]).is_absolute() {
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
    if animation {
        return animation_apng(data);
    }
    simple_container(&data)?;
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(data)).map_err(|_| invalid())?;
    decoder.set_memory_limit(128 * 1024 * 1024);
    let (width, height) = decoder.dimensions();
    let size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(if decoder.has_alpha() { 4 } else { 3 }))
        .ok_or_else(invalid)?;
    if size > MAX_RGB {
        return Err(unsupported("WebP decoded samples exceed the 48 MiB verification limit"));
    }
    if width == 0
        || height == 0
        || width > 8192
        || height > 8192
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

/// Produce composited, full-canvas APNG frames for the animation verifier.
/// Restrict chunks and total decoded data; no EXIF/ICC/XMP is silently dropped.
fn animation_apng(data: Vec<u8>) -> io::Result<()> {
    validate_animation_container(&data)?;
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(data)).map_err(|_| invalid())?;
    decoder.set_memory_limit(128 * 1024 * 1024);
    let (w, h) = decoder.dimensions();
    let frames = decoder.num_frames();
    let size = decoder.output_buffer_size().ok_or_else(invalid)?;
    if !decoder.is_animated() || frames == 0 || frames > 256 || w == 0 || h == 0
        || w > 8192 || h > 8192 || size > MAX_RGB
        || size.checked_mul(frames as usize).filter(|n| *n <= 128 * 1024 * 1024).is_none() {
        return Err(invalid());
    }
    let plays = match decoder.loop_count() {
        image_webp::LoopCount::Forever => 0,
        image_webp::LoopCount::Times(n) => u32::from(n.get()),
    };
    let mut apng = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut apng, w, h);
        encoder.set_color(if decoder.has_alpha() { png::ColorType::Rgba } else { png::ColorType::Rgb });
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder.set_animated(frames, plays).map_err(io::Error::other)?;
        encoder.set_blend_op(png::BlendOp::Source).map_err(io::Error::other)?;
        encoder.set_dispose_op(png::DisposeOp::None).map_err(io::Error::other)?;
        let mut writer = encoder.write_header().map_err(io::Error::other)?;
        let mut frame = vec![0; size];
        for _ in 0..frames {
            let duration = decoder.read_frame(&mut frame).map_err(|_| invalid())?;
            let numerator = u16::try_from(duration).map_err(|_| invalid())?;
            if numerator == 0 { return Err(invalid()); }
            writer.set_frame_delay(numerator, 1000).map_err(io::Error::other)?;
            writer.write_image_data(&frame).map_err(io::Error::other)?;
        }
        writer.finish().map_err(io::Error::other)?;
    }
    if apng.len() > 64 * 1024 * 1024 { return Err(invalid()); }
    io::stdout().lock().write_all(&apng)?;
    Ok(())
}

fn validate_animation_container(data: &[u8]) -> io::Result<()> {
    if data.len() < 30 || &data[..4] != b"RIFF" || &data[8..12] != b"WEBP"
        || u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize + 8 != data.len() {
        return Err(invalid());
    }
    let mut off = 12usize;
    let mut index = 0usize;
    let mut animation_header = false;
    let mut alpha = false;
    while off < data.len() {
        let header = data.get(off..off + 8).ok_or_else(invalid)?;
        let len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let end = off.checked_add(8).and_then(|v| v.checked_add(len)).ok_or_else(invalid)?;
        let next = end.checked_add(len & 1).filter(|v| *v <= data.len()).ok_or_else(invalid)?;
        if len & 1 != 0 && data[end] != 0 { return Err(invalid()); }
        match &header[..4] {
            b"VP8X" if index == 0 && len == 10 && data[off + 8] & !0x12 == 0 && data[off + 8] & 2 != 0 => alpha = data[off + 8] & 0x10 != 0,
            b"ANIM" if index == 1 && len == 6 && (alpha || data[off + 11] == 255) => animation_header = true,
            b"ANMF" if animation_header && len >= 24 => (),
            _ => return Err(invalid()),
        }
        index += 1;
        off = next;
    }
    if !animation_header || index < 3 || index > 258 { return Err(invalid()); }
    Ok(())
}

#[cfg(test)]
mod animation_tests {
    use super::*;
    fn container(alpha_flag: bool, background_alpha: u8) -> Vec<u8> {
        let mut data = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0".to_vec();
        data.extend([if alpha_flag { 0x12 } else { 0x02 }, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        data.extend(b"ANIM\x06\0\0\0"); data.extend([0, 0, 0, background_alpha, 0, 0]);
        data.extend(b"ANMF\x18\0\0\0"); data.extend([0; 24]);
        let size = (data.len() - 8) as u32; data[4..8].copy_from_slice(&size.to_le_bytes());
        data
    }
    #[test]
    fn rejects_transparent_background_without_alpha_channel() {
        assert!(validate_animation_container(&container(false, 0)).is_err());
        assert!(validate_animation_container(&container(false, 255)).is_ok());
        assert!(validate_animation_container(&container(true, 0)).is_ok());
    }
}
fn main() {
    if let Err(error) = run() {
        if error.kind() == io::ErrorKind::Unsupported {
            eprintln!("{error}");
        } else {
            eprintln!("Unsupported or invalid WebP");
        }
        std::process::exit(1);
    }
}
