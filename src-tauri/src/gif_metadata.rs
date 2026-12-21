//! Bounded GIF frame metadata; does not authorize conversion or source actions.
use std::{fs::File, io, path::Path};

pub(crate) struct GifMetadata {
    pub width: u16,
    pub height: u16,
    pub frames: u32,
    pub alpha: bool,
}

pub(crate) fn inspect(path: &Path) -> io::Result<GifMetadata> {
    let file = File::open(path)?;
    if file.metadata()?.len() > 64 * 1024 * 1024 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "GIF exceeds metadata size limit"));
    }
    let mut options = gif::DecodeOptions::new();
    options.skip_frame_decoding(true);
    options.check_frame_consistency(true);
    let mut decoder = options.read_info(file).map_err(io::Error::other)?;
    let (width, height) = (decoder.width(), decoder.height());
    if width == 0 || height == 0 { return Err(io::Error::other("Invalid GIF dimensions")); }
    let (mut frames, mut alpha) = (0u32, false);
    while let Some(frame) = decoder.read_next_frame().map_err(io::Error::other)? {
        frames += 1;
        alpha |= frame.transparent.is_some();
        if frames > 256 { return Err(io::Error::other("GIF exceeds metadata frame limit")); }
    }
    if frames == 0 { return Err(io::Error::other("GIF contains no frames")); }
    Ok(GifMetadata { width, height, frames, alpha })
}
