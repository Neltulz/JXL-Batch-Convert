//! Private pinned TIFF reference decoding and bounded output-sample verification.
//! Unprofiled RGB is accepted only under explicit sRGB assumption. This is not a
//! publication or original-action capability and is not registered with IPC.
use crate::{
    process_runner::run_raster_binary_limited,
    source_identity::{SourceIdentity, SourceSnapshot},
};
use serde::Deserialize;
use std::{
    io::{self, Cursor, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
const MAX_PIXELS: usize = 128 * 1024 * 1024;
pub(crate) const MAX_PROFILE: usize = 1024 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    width: u32,
    height: u32,
    depth: u8,
    alpha: bool,
    ycbcr: bool,
    profile_bytes: usize,
    ancillary: bool,
}
pub struct Reference {
    pub width: u32,
    pub height: u32,
    pub depth: u8,
    pub alpha: bool,
    pub ycbcr: bool,
    pub icc: Option<Vec<u8>>,
    pub ancillary: bool,
    pixels: Vec<u8>,
    source: SourceSnapshot,
    pin: crate::source_identity::ReadPin,
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Conservative preflight used only to decide whether source-exact pixel
/// lossless comparison is meaningful. Conversion performs full validation.
pub(crate) fn needs_color_normalization(source: &Path) -> io::Result<bool> {
    let mut file = std::fs::File::open(source)?;
    let mut header = [0u8; 8];
    file.read_exact(&mut header)?;
    let le = match &header[..4] { b"II\x2a\0" => true, b"MM\0\x2a" => false, _ => return Err(invalid("Invalid TIFF header")) };
    let u16v = |b: [u8; 2]| if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) };
    let u32v = |b: [u8; 4]| if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) };
    file.seek(SeekFrom::Start(u32v(header[4..8].try_into().unwrap()) as u64))?;
    let mut count = [0u8; 2]; file.read_exact(&mut count)?;
    let count = u16v(count);
    if count > 256 { return Err(invalid("Invalid TIFF directory")); }
    let (mut ycbcr, mut icc) = (false, false);
    for _ in 0..count {
        let mut entry = [0u8; 12]; file.read_exact(&mut entry)?;
        match u16v(entry[..2].try_into().unwrap()) {
            262 if u16v(entry[2..4].try_into().unwrap()) == 3 && u32v(entry[4..8].try_into().unwrap()) == 1 => ycbcr = u16v(entry[8..10].try_into().unwrap()) == 6,
            34675 => icc = true,
            _ => (),
        }
    }
    Ok(ycbcr && icc)
}

fn validate_rgb_icc(profile: &[u8]) -> io::Result<()> {
    crate::icc_profile::validate_icc(profile)?;
    if profile.len() < 132
        || !matches!(&profile[12..16], b"scnr" | b"mntr" | b"prtr" | b"spac")
        || &profile[16..20] != b"RGB "
        || !matches!(&profile[20..24], b"XYZ " | b"Lab ")
    {
        return Err(invalid("TIFF ICC profile is not an RGB image profile"));
    }
    let word = |bytes: &[u8]| u32::from_be_bytes(bytes.try_into().unwrap()) as usize;
    let tag_count = word(&profile[128..132]);
    let table_end = tag_count
        .checked_mul(12)
        .and_then(|size| 132usize.checked_add(size))
        .filter(|end| tag_count > 0 && *end <= profile.len())
        .ok_or_else(|| invalid("Invalid TIFF ICC tag table"))?;
    for tag in profile[132..table_end].chunks_exact(12) {
        let offset = word(&tag[4..8]);
        let size = word(&tag[8..12]);
        if offset < table_end
            || size < 8
            || offset
                .checked_add(size)
                .is_none_or(|end| end > profile.len())
        {
            return Err(invalid("Invalid TIFF ICC tag table"));
        }
    }
    Ok(())
}

pub fn read(
    source: &Path,
    expected: &SourceIdentity,
    helper: &Path,
    assume_srgb: bool,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<Reference> {
    if !source.is_absolute()
        || !helper.is_absolute()
        || !source
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("tif") || s.eq_ignore_ascii_case("tiff"))
        || timeout.is_zero()
    {
        return Err(invalid("Invalid TIFF reference request"));
    }
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if &snapshot.identity != expected {
        return Err(invalid("TIFF changed since acceptance"));
    }
    let pin = snapshot.pin_read_only(cancel)?;
    let mode = if assume_srgb {
        "--assume-srgb"
    } else {
        "--require-icc"
    };
    let (mut pixels, stderr) = run_raster_binary_limited(
        helper,
        &[source.as_os_str().into(), mode.into()],
        cancel,
        timeout,
        MAX_PIXELS + MAX_PROFILE,
        512 * 1024 * 1024,
        None,
    )
    .map_err(|e| match e {
        crate::process_runner::ToolError::Cancelled => {
            io::Error::new(io::ErrorKind::Interrupted, "TIFF decoding cancelled")
        }
        crate::process_runner::ToolError::TimedOut => {
            io::Error::new(io::ErrorKind::TimedOut, "TIFF decoding timed out")
        }
        crate::process_runner::ToolError::Failed {
            code: Some(1),
            stderr,
            kind,
        } => match stderr.trim() {
            "Unsupported or invalid TIFF" => io::Error::new(
                io::ErrorKind::Unsupported,
                "TIFF layout, alpha or metadata needs review",
            ),
            "TIFF without an ICC profile requires the sRGB assumption"
            | "JPEG-compressed TIFF conversion is not yet supported" => {
                io::Error::new(io::ErrorKind::Unsupported, stderr.trim())
            }
            _ => io::Error::other(crate::process_runner::ToolError::Failed {
                code: Some(1),
                kind,
                stderr,
            }),
        },
        other => io::Error::other(other),
    })?;
    let meta: Metadata =
        serde_json::from_str(stderr.trim()).map_err(|_| invalid("Invalid TIFF helper metadata"))?;
    let sample_bytes = (meta.width as usize)
        .checked_mul(meta.height as usize)
        .and_then(|v| v.checked_mul(if meta.alpha { 4 } else { 3 }))
        .and_then(|v| v.checked_mul((meta.depth / 8) as usize))
        .filter(|bytes| *bytes <= MAX_PIXELS);
    if meta.width == 0
        || meta.height == 0
        || meta.width > 8192
        || meta.height > 8192
        || !matches!(meta.depth, 8 | 16)
        || (meta.ycbcr && (meta.alpha || meta.depth != 8))
        || meta.profile_bytes > MAX_PROFILE
        || (!assume_srgb && meta.profile_bytes == 0)
        || sample_bytes.and_then(|size| size.checked_add(meta.profile_bytes)) != Some(pixels.len())
    {
        return Err(invalid("TIFF helper dimensions or samples invalid"));
    }
    let icc = if meta.profile_bytes == 0 {
        None
    } else {
        let profile = pixels.split_off(pixels.len() - meta.profile_bytes);
        validate_rgb_icc(&profile)?;
        Some(profile)
    };
    pin.assert_unchanged(cancel)?;
    snapshot.assert_unchanged(cancel)?;
    Ok(Reference {
        width: meta.width,
        height: meta.height,
        depth: meta.depth,
        alpha: meta.alpha,
        ycbcr: meta.ycbcr,
        icc,
        ancillary: meta.ancillary,
        pixels,
        source: snapshot,
        pin,
    })
}
impl Reference {
    pub(crate) fn pixels(&self) -> &[u8] {
        &self.pixels
    }
    pub fn assert_unchanged(&self, cancel: &AtomicBool) -> io::Result<()> {
        self.pin.assert_unchanged(cancel)?;
        self.source.assert_unchanged(cancel)
    }
    /// PNG must come from an independent bounded JXL decoder; exact mode checks
    /// all samples, lossy mode checks geometry, precision, color and exact alpha.
    pub fn verify_png(&self, data: &[u8], lossless: bool, cancel: &AtomicBool) -> io::Result<()> {
        if data.len() > 160 * 1024 * 1024 || cancel.load(Ordering::Relaxed) {
            return Err(invalid("Invalid TIFF verification input"));
        }
        let mut decoder = png::Decoder::new(Cursor::new(data));
        decoder.set_limits(png::Limits { bytes: MAX_PIXELS });
        decoder.set_transformations(png::Transformations::IDENTITY);
        let mut reader = decoder
            .read_info()
            .map_err(|_| invalid("Invalid decoded PNG"))?;
        let info = reader.info();
        let color = if self.alpha {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        };
        let depth = if self.depth == 16 {
            png::BitDepth::Sixteen
        } else {
            png::BitDepth::Eight
        };
        let color_verified = match &self.icc {
            Some(icc) if lossless => {
                info.srgb.is_none() && info.icc_profile.as_deref() == Some(icc.as_slice())
            }
            Some(_) => info.srgb.is_some() || info.icc_profile.is_some(),
            None => info.srgb.is_some() && info.icc_profile.is_none(),
        };
        if info.width != self.width
            || info.height != self.height
            || info.color_type != color
            || info.bit_depth != depth
            || info.interlaced
            || !color_verified
            || reader.output_buffer_size() != self.pixels.len()
        {
            return Err(invalid("Decoded TIFF output properties differ"));
        }
        let mut pixels = vec![0; self.pixels.len()];
        let frame = reader
            .next_frame(&mut pixels)
            .map_err(|_| invalid("Decoded PNG samples invalid"))?;
        if frame.buffer_size() != pixels.len() {
            return Err(invalid("Decoded PNG samples incomplete"));
        }
        if lossless && pixels != self.pixels {
            return Err(invalid("Lossless TIFF samples differ"));
        }
        if !lossless && self.alpha {
            let size = (self.depth / 8) as usize;
            let stride = size * 4;
            for (i, (a, b)) in self
                .pixels
                .chunks_exact(stride)
                .zip(pixels.chunks_exact(stride))
                .enumerate()
            {
                if i % 4096 == 0 && cancel.load(Ordering::Relaxed) {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "TIFF verification cancelled",
                    ));
                }
                if a[3 * size..] != b[3 * size..] {
                    return Err(invalid("TIFF alpha samples differ"));
                }
            }
        }
        self.assert_unchanged(cancel)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};
    use tiff::{
        encoder::{colortype, TiffEncoder},
        tags::ExtraSamples,
    };
    fn helper() -> PathBuf {
        std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("tiff_reference.exe")
    }
    fn fixture(path: &Path, depth: u8, alpha: bool) -> Vec<u8> {
        let mut file = fs::File::create(path).unwrap();
        let mut enc = TiffEncoder::new(&mut file).unwrap();
        if depth == 8 {
            let mut img = enc.new_image::<colortype::RGB8>(2, 1).unwrap();
            if alpha {
                img.extra_samples(&[ExtraSamples::UnassociatedAlpha])
                    .unwrap();
            }
            let data = if alpha {
                vec![10, 20, 30, 40, 50, 60, 70, 80]
            } else {
                vec![10, 20, 30, 50, 60, 70]
            };
            img.write_data(&data).unwrap();
            data
        } else {
            let mut img = enc.new_image::<colortype::RGB16>(2, 1).unwrap();
            if alpha {
                img.extra_samples(&[ExtraSamples::UnassociatedAlpha])
                    .unwrap();
            }
            let data = if alpha {
                vec![1u16, 257, 12345, 65535, 5, 321, 2222, 4444]
            } else {
                vec![1u16, 257, 12345, 5, 321, 2222]
            };
            img.write_data(&data).unwrap();
            data.into_iter().flat_map(u16::to_be_bytes).collect()
        }
    }
    fn png_bytes(data: &[u8], depth: u8, alpha: bool) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 2, 1);
            enc.set_color(if alpha {
                png::ColorType::Rgba
            } else {
                png::ColorType::Rgb
            });
            enc.set_depth(if depth == 16 {
                png::BitDepth::Sixteen
            } else {
                png::BitDepth::Eight
            });
            enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            enc.write_header().unwrap().write_image_data(data).unwrap();
        }
        out
    }
    #[test]
    fn bounded_helper_and_real_jxl_outputs_verify_rgb_and_alpha() {
        let helper = helper();
        assert!(
            helper.is_file(),
            "build tiff_reference helper before running tests"
        );
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (encoder, decoder) = (bin.join("cjxl.exe"), bin.join("djxl.exe"));
        assert!(encoder.is_file() && decoder.is_file());
        let root = std::env::temp_dir().join(format!("tiff-reference-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        for depth in [8, 16] {
            for alpha in [false, true] {
                let source = root.join(format!("{depth}-{alpha}.tif"));
                let expected = fixture(&source, depth, alpha);
                let before = fs::read(&source).unwrap();
                let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
                assert!(read(&source, &identity, &helper, false, &cancel, timeout).is_err());
                let mut wrong = identity.clone();
                wrong.sha256 = "0".repeat(64);
                assert!(read(&source, &wrong, &helper, true, &cancel, timeout).is_err());
                let reference = read(&source, &identity, &helper, true, &cancel, timeout).unwrap();
                assert!(fs::write(&source, b"changed").is_err());
                assert_eq!(reference.pixels, expected);
                assert_eq!(
                    (
                        reference.width,
                        reference.height,
                        reference.depth,
                        reference.alpha
                    ),
                    (2, 1, depth, alpha)
                );
                let png = png_bytes(&expected, depth, alpha);
                reference.verify_png(&png, true, &cancel).unwrap();
                let mut changed = expected.clone();
                changed[0] ^= 1;
                assert!(reference
                    .verify_png(&png_bytes(&changed, depth, alpha), true, &cancel)
                    .is_err());
                assert!(reference
                    .verify_png(&png_bytes(&changed, depth, alpha), false, &cancel)
                    .is_ok());
                if alpha {
                    let mut changed = expected.clone();
                    *changed.last_mut().unwrap() ^= 1;
                    assert!(reference
                        .verify_png(&png_bytes(&changed, depth, alpha), false, &cancel)
                        .is_err());
                }
                let input = root.join(format!("{depth}-{alpha}.png"));
                fs::write(&input, png).unwrap();
                for distance in [0, 1] {
                    let output = root.join(format!("{depth}-{alpha}-{distance}.jxl"));
                    crate::process_runner::run_tool(
                        &encoder,
                        &[
                            input.as_os_str().into(),
                            output.as_os_str().into(),
                            format!("--distance={distance}").into(),
                            "--num_threads=1".into(),
                            "--keep_invisible=1".into(),
                        ],
                        &cancel,
                        timeout,
                    )
                    .unwrap();
                    let decoded = crate::process_runner::run_tool_binary(
                        &decoder,
                        &[
                            output.as_os_str().into(),
                            "-".into(),
                            "--output_format=png".into(),
                            format!("--bits_per_sample={depth}").into(),
                            "--num_threads=1".into(),
                        ],
                        &cancel,
                        timeout,
                        1024 * 1024,
                    )
                    .unwrap();
                    reference
                        .verify_png(&decoded, distance == 0, &cancel)
                        .unwrap();
                }
                assert_eq!(fs::read(&source).unwrap(), before);
                drop(reference);
            }
        }
        fs::remove_dir_all(root).unwrap();
    }
}
