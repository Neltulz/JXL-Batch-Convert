//! Experimental independent HEIC SDR decoder. Caller must cap process memory.
use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    path::Path,
};
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Unsupported or invalid HEIC")
}
fn run() -> io::Result<()> {
    let args: Vec<_> = env::args_os().collect();
    if args.len() != 3 || args[2] != "--accept-srgb" || !Path::new(&args[1]).is_absolute() {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    File::open(&args[1])?
        .take(64 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err(invalid());
    }
    let info = heic_rs::probe(&bytes).map_err(|_| invalid())?;
    if heic_rs::images(&bytes).map_err(|_| invalid())?.len() != 1
        || info.bit_depth != 8
        || info.chroma != heic_rs::ChromaFormat::Yuv444
        || info.has_alpha
        || info.has_icc
        || info.has_exif
        || info.has_xmp
        || info.is_grid
        || info.width != info.coded_width
        || info.height != info.coded_height
        || info.mirror.is_some()
        || info.rotation.degrees() != 0
        || u64::from(info.width) * u64::from(info.height) > 4_000_000
    {
        return Err(invalid());
    }
    let ctx = heic_rs::context::Context::open(&bytes).map_err(|_| invalid())?;
    let color = ctx
        .declared_nclx(info.primary_item)
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
    if color.primaries != 1 || color.transfer != 13 || !matches!(color.matrix_code, 1 | 6) {
        return Err(invalid());
    }
    let options = heic_rs::DecodeOptions::default()
        .with_max_pixels(Some(4_000_000))
        .with_strict(true)
        .with_threads(Some(1));
    let image = heic_rs::decode(&bytes, &options).map_err(|_| invalid())?;
    if image.width != info.width
        || image.height != info.height
        || image.data.len() != image.width as usize * image.height as usize * 3
    {
        return Err(invalid());
    }
    io::stdout().lock().write_all(&image.data)?;
    eprintln!("{{\"width\":{},\"height\":{}}}", image.width, image.height);
    Ok(())
}
fn main() {
    if run().is_err() {
        eprintln!("Unsupported or invalid HEIC");
        std::process::exit(1);
    }
}
