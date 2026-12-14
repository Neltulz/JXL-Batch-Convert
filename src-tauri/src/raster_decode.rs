//! Private raster decoding foundation, not permission to publish or alter sources.
//! Scratch is deliberately retained. Full color/pixel equivalence and race-safe
//! scratch ownership must be verified before this is used in conversion.
use crate::{
    png_metadata,
    process_runner::run_tool,
    raster_inspection::{self, RasterFrame},
    source_identity::SourceSnapshot,
};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub struct PreparedRaster {
    pub scratch: PathBuf,
    pub intermediate: PathBuf,
    pub frame: RasterFrame,
    pub metadata: png_metadata::PngMetadata,
    source: SourceSnapshot,
    decoded: SourceSnapshot,
    profile: Option<SourceSnapshot>,
}
impl PreparedRaster {
    pub fn assert_unchanged(&self, cancel: &AtomicBool) -> io::Result<()> {
        self.source.assert_unchanged(cancel)?;
        self.decoded.assert_unchanged(cancel)?;
        if let Some(profile) = &self.profile {
            profile.assert_unchanged(cancel)?;
        }
        Ok(())
    }
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn coder(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" => "PNG",
            "webp" => "WEBP",
            "tif" | "tiff" => "TIFF",
            "bmp" | "dib" => "BMP",
            "heic" | "heif" => "HEIC",
            "jp2" => "JP2",
            "j2k" | "j2c" | "jpc" => "J2K",
            "psd" => "PSD",
            "psb" => "PSB",
            "tga" | "icb" | "vda" | "vst" => "TGA",
            "ico" => "ICO",
            "cur" => "CUR",
            "dds" => "DDS",
            "pcx" => "PCX",
            "qoi" => "QOI",
            "pbm" => "PBM",
            "pgm" => "PGM",
            "xbm" => "XBM",
            "xpm" => "XPM",
            "sgi" | "rgb" | "rgba" | "bw" => "SGI",
            "ras" | "sun" => "SUN",
            "ff" | "farbfeld" => "FARBFELD",
            "dcx" => "DCX",
            "pict" | "pct" => "PICT",
            "six" | "sixel" => "SIXEL",
            "wbmp" => "WBMP",
            "otb" => "OTB",
            "mtv" => "MTV",
            "palm" => "PALM",
            "pdb" => "PDB",
            "cal" | "cals" => "CALS",
            "mng" => "MNG",
            _ => return None,
        },
    )
}
fn real_scratch_root(root: &Path) -> io::Result<()> {
    if !root.is_absolute() {
        return Err(invalid("Scratch root must be absolute"));
    }
    for ancestor in root.ancestors() {
        let metadata = fs::symlink_metadata(ancestor)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(invalid(
                "Scratch ancestry must contain only real directories",
            ));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(invalid("Scratch ancestry contains a reparse point"));
            }
        }
    }
    Ok(())
}
fn expected_dimensions(frame: &RasterFrame, report: &str) -> io::Result<(u32, u32)> {
    let line = report
        .lines()
        .filter(|line| !line.trim().is_empty())
        .nth(frame.index)
        .ok_or_else(|| invalid("Missing selected frame"))?;
    let orientation = line
        .split('|')
        .nth(6)
        .ok_or_else(|| invalid("Missing orientation"))?
        .trim();
    match orientation {
        "Undefined" | "TopLeft" | "TopRight" | "BottomRight" | "BottomLeft" => {
            Ok((frame.width, frame.height))
        }
        "LeftTop" | "RightTop" | "RightBottom" | "LeftBottom" => Ok((frame.height, frame.width)),
        _ => Err(invalid("Unsupported image orientation")),
    }
}
fn validate_png_dimensions(path: &Path, expected: (u32, u32)) -> io::Result<()> {
    let mut header = [0u8; 26];
    File::open(path)?.read_exact(&mut header)?;
    if header[..8] != [137, 80, 78, 71, 13, 10, 26, 10]
        || &header[12..16] != b"IHDR"
        || u32::from_be_bytes(header[16..20].try_into().unwrap()) != expected.0
        || u32::from_be_bytes(header[20..24].try_into().unwrap()) != expected.1
        || header[24] != 16
        || header[25] != 6
    {
        return Err(invalid(
            "Raster output dimensions, precision, or alpha layout differ",
        ));
    }
    Ok(())
}
/// Use a trusted ImageMagick executable and a user-authorized source. Failed
/// and successful scratch are retained for owner-controlled cleanup.
pub fn prepare(
    source: &Path,
    scratch_root: &Path,
    executable: &Path,
    threads: u32,
    max_bytes: u64,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<PreparedRaster> {
    if !source.is_absolute()
        || !executable.is_absolute()
        || !(1..=64).contains(&threads)
        || timeout.is_zero()
        || max_bytes == 0
    {
        return Err(invalid("Invalid raster preparation request"));
    }
    let coder = coder(source).ok_or_else(|| invalid("Unsupported raster input"))?;
    // ImageMagick treats brackets as scene selectors; refuse ambiguous paths.
    let source_text = source
        .to_str()
        .filter(|v| !v.contains(['[', ']', '\r', '\n']))
        .ok_or_else(|| invalid("Source path cannot be safely interpreted by ImageMagick"))?;
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Raster preparation cancelled",
        ));
    }
    real_scratch_root(scratch_root)?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid raster deadline"))?;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "Raster deadline expired"))
    };
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    let scratch = scratch_root.join(format!("jxl-raster-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&scratch)?;
    let output = scratch.join("decoded.png");
    let source_arg = format!("{coder}:{source_text}");
    let limits: Vec<OsString> = vec![
        "-limit".into(),
        "thread".into(),
        threads.to_string().into(),
        "-limit".into(),
        "memory".into(),
        "512MiB".into(),
        "-limit".into(),
        "map".into(),
        "1GiB".into(),
        "-limit".into(),
        "disk".into(),
        "0".into(),
    ];
    let mut args: Vec<OsString> = vec!["identify".into(), "-quiet".into()];
    args.extend(limits.clone());
    args.extend([
        "-ping".into(),
        "-format".into(),
        "%w|%h|%z|%[colorspace]|%[profiles]|%[heic:cicp]|%[orientation]\n".into(),
        source_arg.clone().into(),
    ]);
    let report = run_tool(executable, &args, cancel, remaining()?).map_err(io::Error::other)?;
    snapshot.assert_unchanged(cancel)?;
    let frame = raster_inspection::select_frame(coder, &report.stdout).map_err(invalid)?;
    let dimensions = expected_dimensions(&frame, &report.stdout)?;
    let raw_bytes = u64::from(frame.width)
        .checked_mul(u64::from(frame.height))
        .and_then(|v| v.checked_mul(8))
        .ok_or_else(|| invalid("Raster dimensions exceed resource budget"))?;
    if raw_bytes > max_bytes {
        return Err(invalid("Raster intermediate exceeds resource budget"));
    }
    let mut color = Vec::<OsString>::new();
    let mut profile = None;
    if frame.colorspace.eq_ignore_ascii_case("CMYK") {
        if frame
            .profiles
            .split(',')
            .any(|s| s.trim().eq_ignore_ascii_case("icc"))
        {
            let profile_path = executable
                .parent()
                .ok_or_else(|| invalid("Missing ImageMagick directory"))?
                .join("sRGB.icc");
            profile = Some(SourceSnapshot::capture(&profile_path, cancel)?);
            color.extend(["-profile".into(), profile_path.as_os_str().into()]);
        } else {
            color.extend(["-colorspace".into(), "sRGB".into()]);
        }
    }
    let mut args = limits;
    args.push(format!("{source_arg}[{}]", frame.index).into());
    args.push("-auto-orient".into());
    args.extend(color);
    args.extend([
        "-depth".into(),
        "16".into(),
        format!("PNG64:{}", output.display()).into(),
    ]);
    run_tool(executable, &args, cancel, remaining()?).map_err(io::Error::other)?;
    snapshot.assert_unchanged(cancel)?;
    if let Some(profile) = &profile {
        profile.assert_unchanged(cancel)?;
    }
    let decoded = SourceSnapshot::capture(&output, cancel)?;
    if decoded.identity.size == 0 || decoded.identity.size > max_bytes {
        return Err(invalid("Raster intermediate exceeds resource budget"));
    }
    let metadata = png_metadata::inspect(&output, cancel)?;
    validate_png_dimensions(&output, dimensions)?;
    if metadata.depth != 16 {
        return Err(invalid("Image decoder did not retain 16-bit precision"));
    }
    if profile.is_some() && !metadata.has_icc {
        return Err(invalid("Converted CMYK image has no output color profile"));
    }
    decoded.assert_unchanged(cancel)?;
    snapshot.assert_unchanged(cancel)?;
    Ok(PreparedRaster {
        scratch,
        intermediate: output,
        frame,
        metadata,
        source: snapshot,
        decoded,
        profile,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn magick() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/imagemagick/magick.exe")
    }
    fn fixture() -> PathBuf {
        let root = std::env::temp_dir().join(format!("jxlbc-raster-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        root
    }
    #[test]
    fn real_bmp_and_png_decode_to_16bit_rgba_without_modifying_input() {
        let tool = magick();
        assert!(tool.is_file(), "Bundled ImageMagick missing");
        let root = fixture();
        let cancel = AtomicBool::new(false);
        for extension in ["bmp", "png"] {
            let input = root.join(format!("input.{extension}"));
            run_tool(
                &tool,
                &[
                    "-size".into(),
                    "3x2".into(),
                    "xc:red".into(),
                    input.as_os_str().into(),
                ],
                &cancel,
                Duration::from_secs(30),
            )
            .unwrap();
            let bytes = fs::read(&input).unwrap();
            let result = prepare(
                &input,
                &root,
                &tool,
                1,
                1024 * 1024,
                Duration::from_secs(30),
                &cancel,
            )
            .unwrap();
            assert_eq!((result.frame.width, result.frame.height), (3, 2));
            assert_eq!(result.metadata.depth, 16);
            result.assert_unchanged(&cancel).unwrap();
            assert_eq!(fs::read(input).unwrap(), bytes);
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_unprofiled_cmyk_tiff_becomes_srgb_png() {
        let root = fixture();
        let tool = magick();
        let input = root.join("cmyk.tiff");
        let cancel = AtomicBool::new(false);
        run_tool(
            &tool,
            &[
                "-size".into(),
                "2x2".into(),
                "xc:cyan".into(),
                "-colorspace".into(),
                "CMYK".into(),
                input.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let before = fs::read(&input).unwrap();
        let result = prepare(
            &input,
            &root,
            &tool,
            1,
            1024 * 1024,
            Duration::from_secs(30),
            &cancel,
        )
        .unwrap();
        assert_eq!(result.frame.colorspace, "CMYK");
        assert_eq!(result.metadata.depth, 16);
        assert_eq!(fs::read(&input).unwrap(), before);
        result.assert_unchanged(&cancel).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn orientation_dimensions_follow_auto_orient() {
        let frame = RasterFrame {
            width: 7,
            height: 3,
            depth: 8,
            colorspace: "sRGB".into(),
            profiles: String::new(),
            index: 0,
        };
        assert_eq!(
            expected_dimensions(&frame, "7|3|8|sRGB|||RightTop").unwrap(),
            (3, 7)
        );
        assert!(expected_dimensions(&frame, "7|3|8|sRGB|||Unknown").is_err());
    }
    #[test]
    fn rejects_ambiguous_paths_and_budget_without_modifying_source() {
        let root = fixture();
        let input = root.join("x[1].bmp");
        fs::write(&input, b"original").unwrap();
        assert!(prepare(
            &input,
            &root,
            &magick(),
            1,
            10,
            Duration::from_secs(1),
            &AtomicBool::new(false)
        )
        .is_err());
        assert_eq!(fs::read(&input).unwrap(), b"original");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
