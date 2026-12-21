//! Read-only, bounded raster preview foundation. This is not an IPC endpoint.
//!
//! It currently supports only ordinary SDR rasters and does not inspect ICC/HDR
//! metadata or complex formats. The caller must supply a trusted executable and
//! a previously authorized source. On Windows a read pin holds the source and
//! its ancestors against replacement while the decoder reads it.

use std::{ffi::OsString, io::{self, Read}, path::Path, sync::atomic::AtomicBool, time::Duration};

#[derive(Clone, Copy, Debug)]
pub enum RasterFormat {
    Png,
    Jpeg,
    Webp,
    Tiff,
    Bmp,
    Gif,
    Ppm,
    Avif,
    Heic,
    Jxl,
    Tga,
    Psd,
    Psb,
    Jp2,
    Pnm,
    Pam,
    Ico,
    Dds,
}

impl RasterFormat {
    fn coder(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Webp => "WEBP",
            Self::Tiff => "TIFF",
            Self::Bmp => "BMP",
            Self::Gif => "GIF",
            Self::Ppm => "PPM",
            Self::Avif => "AVIF",
            Self::Heic => "HEIC",
            Self::Jxl => "JXL",
            Self::Tga => "TGA",
            Self::Psd => "PSD",
            Self::Psb => "PSB",
            Self::Jp2 => "JP2",
            Self::Pnm => "PNM",
            Self::Pam => "PAM",
            Self::Ico => "ICO",
            Self::Dds => "DDS",
        }
    }
}

#[derive(Debug)]
pub struct Thumbnail {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Run only from a backend worker. The executable is invoked directly, not via a shell.
pub fn render_raster(
    executable: &Path,
    source: &Path,
    format: RasterFormat,
    max_dimension: u32,
    max_bytes: usize,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<Thumbnail> {
    render_with_runner(
        executable,
        source,
        format,
        max_dimension,
        max_bytes,
        timeout,
        cancel,
        run_binary,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_with_runner(
    executable: &Path,
    source: &Path,
    format: RasterFormat,
    max_dimension: u32,
    max_bytes: usize,
    timeout: Duration,
    cancel: &AtomicBool,
    runner: impl FnOnce(&Path, &[OsString], usize, Duration, &AtomicBool) -> io::Result<Vec<u8>>,
) -> io::Result<Thumbnail> {
    if !source.is_absolute()
        || !executable.is_absolute()
        || max_dimension == 0
        || max_dimension > 1600
        || max_bytes == 0
        || max_bytes > 16 * 1024 * 1024
        || timeout.is_zero()
        || timeout > Duration::from_secs(30)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid preview request",
        ));
    }
    #[cfg(windows)]
    let directory = crate::output_commit::journal_io::LockedDirectory::open(
        source.parent().ok_or_else(|| invalid("Preview source has no parent"))?,
    )?;
    #[cfg(windows)]
    let pin = directory.read_locked(source)?;
    #[cfg(windows)]
    let before = pin.metadata()?;
    #[cfg(not(windows))]
    let source_snapshot = crate::source_identity::SourceSnapshot::capture(source, cancel)?;
    // Some image files have the wrong extension. Choose a coder from the
    // signature for common formats while the source is pinned, retaining the
    // explicit extension-based coder for formats without a unique signature.
    let mut signature = Vec::with_capacity(16);
    std::fs::File::open(source)?.take(16).read_to_end(&mut signature)?;
    let format = detected_raster(&signature).unwrap_or(format);
    let mut input = OsString::from(format!("{}:", format.coder()));
    input.push(source.as_os_str());
    input.push("[0]");
    // Many formats (including WebP) require a full-size pixel cache before
    // resize. Keep it bounded and private, and clean it up on every exit.
    let cache_dir = tempfile::Builder::new().prefix("jxl-preview-").tempdir()?;
    let mut args: Vec<OsString> = [
        "-limit", "thread", "1", "-limit", "memory", "128MiB", "-limit", "map", "256MiB", "-limit",
        "disk", "2GiB", "-limit", "time", "30",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    let mut setting = OsString::from("registry:temporary-path=");
    setting.push(cache_dir.path().as_os_str());
    args.extend([OsString::from("-define"), setting]);
    // Decode JPEGs near preview size instead of allocating a full-resolution
    // pixel cache; large photos otherwise exceed the bounded preview budget.
    if matches!(format, RasterFormat::Jpeg) {
        args.push("-define".into());
        args.push(format!("jpeg:size={}x{}", max_dimension * 2, max_dimension * 2).into());
    }
    args.extend(
        std::iter::once(input)
            .chain(
                ["-auto-orient", "-colorspace", "sRGB", "-resize"]
                    .into_iter()
                    .map(OsString::from),
            )
            .chain(std::iter::once(OsString::from(format!(
                "{max_dimension}x{max_dimension}>"
            ))))
            .chain(
                ["-strip", "-define", "png:include-chunk=sRGB", "-depth", "8", "PNG32:-"]
                    .into_iter()
                    .map(OsString::from),
            ),
    );
    let png = runner(executable, &args, max_bytes, timeout, cancel)?;
    #[cfg(windows)]
    {
        let after = pin.metadata()?;
        if before.len() != after.len() || before.modified()? != after.modified()? {
            return Err(invalid("Preview source changed while reading"));
        }
    }
    #[cfg(not(windows))]
    source_snapshot.assert_unchanged(cancel)?;
    validate_png(png, max_dimension)
}

fn detected_raster(signature: &[u8]) -> Option<RasterFormat> {
    if signature.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(RasterFormat::Png)
    } else if signature.starts_with(b"\xff\xd8\xff") {
        Some(RasterFormat::Jpeg)
    } else if signature.len() >= 12 && &signature[..4] == b"RIFF" && &signature[8..12] == b"WEBP" {
        Some(RasterFormat::Webp)
    } else {
        None
    }
}

fn validate_png(png: Vec<u8>, max_dimension: u32) -> io::Result<Thumbnail> {
    if png.len() < 33
        || png[..8] != [137, 80, 78, 71, 13, 10, 26, 10]
        || png[8..12] != [0, 0, 0, 13]
        || &png[12..16] != b"IHDR"
    {
        return Err(invalid("Invalid PNG preview"));
    }
    let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
    if width == 0 || height == 0 || width > max_dimension || height > max_dimension {
        return Err(invalid("Preview dimensions exceed limit"));
    }
    let mut offset = 8usize;
    let mut seen_idat = false;
    let mut seen_end = false;
    while offset < png.len() {
        let header_end = offset
            .checked_add(8)
            .filter(|end| *end <= png.len())
            .ok_or_else(|| invalid("Truncated PNG chunk"))?;
        let size = u32::from_be_bytes(png[offset..offset + 4].try_into().unwrap()) as usize;
        let end = header_end
            .checked_add(size)
            .and_then(|n| n.checked_add(4))
            .filter(|end| *end <= png.len())
            .ok_or_else(|| invalid("Truncated PNG chunk"))?;
        let kind = &png[offset + 4..header_end];
        let expected = u32::from_be_bytes(png[end - 4..end].try_into().unwrap());
        if png_crc32(&png[offset + 4..end - 4]) != expected {
            return Err(invalid("Invalid PNG chunk checksum"));
        }
        if kind == b"IHDR" && offset != 8 {
            return Err(invalid("Duplicate PNG header"));
        }
        if kind == b"IDAT" {
            seen_idat = true;
        }
        if kind == b"IEND" {
            if size != 0 || end != png.len() || !seen_idat {
                return Err(invalid("Invalid PNG end"));
            }
            seen_end = true;
            break;
        }
        offset = end;
    }
    if !seen_end {
        return Err(invalid("Incomplete PNG preview"));
    }
    Ok(Thumbnail { png, width, height })
}

fn png_crc32(bytes: &[u8]) -> u32 {
    const fn table() -> [u32; 256] {
        let mut result = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut value = i as u32;
            let mut bit = 0;
            while bit < 8 {
                value = if value & 1 != 0 {
                    0xedb88320 ^ (value >> 1)
                } else {
                    value >> 1
                };
                bit += 1;
            }
            result[i] = value;
            i += 1;
        }
        result
    }
    const TABLE: [u32; 256] = table();
    let mut crc = !0u32;
    for byte in bytes {
        crc = TABLE[((crc ^ u32::from(*byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

fn run_binary(
    executable: &Path,
    args: &[OsString],
    max_bytes: usize,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<Vec<u8>> {
    crate::process_runner::run_tool_binary(executable, args, cancel, timeout, max_bytes).map_err(
        |error| match error {
            crate::process_runner::ToolError::Cancelled => {
                io::Error::new(io::ErrorKind::Interrupted, error)
            }
            crate::process_runner::ToolError::TimedOut => {
                io::Error::new(io::ErrorKind::TimedOut, error)
            }
            crate::process_runner::ToolError::OutputTooLarge => {
                invalid("Preview exceeds byte limit")
            }
            other => io::Error::other(other),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn fixture_dir() -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("jxl-preview-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        path
    }
    fn magick() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/imagemagick/magick.exe")
    }

    #[test]
    #[ignore = "requires explicitly selected image sources"]
    fn selected_sources_generate_thumbnails_without_changes() {
        let cancel = AtomicBool::new(false);
        let sources = std::env::var_os("JXL_TEST_IMAGES").expect("image sources");
        for source in std::env::split_paths(&sources) {
            let format = match source.extension().and_then(|v| v.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
                "png" => RasterFormat::Png,
                "jpg" | "jpeg" => RasterFormat::Jpeg,
                "webp" => RasterFormat::Webp,
                "tif" | "tiff" => RasterFormat::Tiff,
                _ => panic!("unsupported test source"),
            };
            let before = crate::source_identity::SourceSnapshot::capture(&source, &cancel).unwrap().identity;
            let image = render_raster(&magick(), &source, format, 192, 1024 * 1024,
                Duration::from_secs(30), &cancel)
                .unwrap_or_else(|error| panic!("{}: {error}", source.display()));
            assert!(image.width > 0 && image.height > 0);
            assert_eq!(crate::source_identity::SourceSnapshot::capture(&source, &cancel).unwrap().identity, before);
        }
    }
    #[test]
    fn renders_disposable_fixture_without_touching_source() {
        if !magick().exists() {
            return;
        }
        let dir = fixture_dir();
        let source = dir.join("image.ppm");
        let bytes = b"P3\n2 1\n255\n255 0 0 0 255 0\n";
        fs::write(&source, bytes).unwrap();
        let result = render_raster(
            &magick(),
            &source,
            RasterFormat::Ppm,
            192,
            256 * 1024,
            Duration::from_secs(10),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!((result.width, result.height), (2, 1));
        let mut corrupted = result.png.clone();
        corrupted[29] ^= 1;
        assert!(validate_png(corrupted, 192).is_err());
        assert!(validate_png(result.png[..result.png.len() - 1].to_vec(), 192).is_err());
        assert_eq!(fs::read(&source).unwrap(), bytes);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn renders_large_png_with_bounded_cache() {
        use std::io::Write;
        if !magick().exists() { return; }
        let dir = fixture_dir();
        let source = dir.join("large.png");
        {
            let mut encoder = png::Encoder::new(fs::File::create(&source).unwrap(), 8192, 8192);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            let mut stream = writer.stream_writer().unwrap();
            let row = vec![127u8; 8192 * 3];
            for _ in 0..8192 { stream.write_all(&row).unwrap(); }
            stream.finish().unwrap();
        }
        let result = render_raster(&magick(), &source, RasterFormat::Png, 192, 256 * 1024,
            Duration::from_secs(30), &AtomicBool::new(false)).unwrap();
        assert_eq!((result.width, result.height), (192, 192));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn uses_bounded_cache_and_detects_mislabeled_webp() {
        if !magick().exists() { return; }
        let dir = fixture_dir();
        let webp = dir.join("source.webp");
        let mislabeled = dir.join("source.png");
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &magick(),
            &["-size".into(), "8x8".into(), "gradient:red-blue".into(), webp.as_os_str().into()],
            &cancel,
            Duration::from_secs(30),
        ).unwrap();
        fs::copy(&webp, &mislabeled).unwrap();
        let result = render_raster(&magick(), &mislabeled, RasterFormat::Png, 192, 256 * 1024,
            Duration::from_secs(10), &cancel).unwrap();
        assert_eq!((result.width, result.height), (8, 8));
        let error = render_with_runner(&magick(), &mislabeled, RasterFormat::Png, 192, 256 * 1024,
            Duration::from_secs(10), &cancel, |_, args, _, _, _| {
                assert!(args.iter().any(|arg| arg.to_string_lossy().starts_with("WEBP:")));
                assert!(args.windows(3).any(|args| args == ["-limit", "disk", "2GiB"]));
                assert!(args.iter().any(|arg| arg.to_string_lossy().starts_with("registry:temporary-path=")));
                Err(io::Error::other("inspected arguments"))
            }).unwrap_err();
        assert_eq!(error.to_string(), "inspected arguments");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn rejects_overflow_and_bad_headers() {
        assert!(validate_png(vec![0; 33], 192).is_err());
        assert!(render_raster(
            Path::new("x"),
            Path::new("y"),
            RasterFormat::Png,
            0,
            1,
            Duration::from_secs(1),
            &AtomicBool::new(false)
        )
        .is_err());
    }
    #[test]
    fn rejects_oversize_and_honors_precancellation() {
        if !magick().exists() {
            return;
        }
        let dir = fixture_dir();
        let source = dir.join("image.ppm");
        fs::write(&source, b"P3\n1 1\n255\n1 2 3\n").unwrap();
        assert!(render_raster(
            &magick(),
            &source,
            RasterFormat::Ppm,
            192,
            1,
            Duration::from_secs(10),
            &AtomicBool::new(false)
        )
        .is_err());
        assert_eq!(
            render_raster(
                &magick(),
                &source,
                RasterFormat::Ppm,
                192,
                10000,
                Duration::from_secs(1),
                &AtomicBool::new(true)
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn rejects_malformed_dimensions() {
        let mut data = vec![0u8; 33];
        data[..8].copy_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
        data[8..12].copy_from_slice(&13u32.to_be_bytes());
        data[12..16].copy_from_slice(b"IHDR");
        data[16..20].copy_from_slice(&193u32.to_be_bytes());
        data[20..24].copy_from_slice(&1u32.to_be_bytes());
        assert!(validate_png(data, 192).is_err());
    }
    #[test]
    fn rejects_source_changed_during_render() {
        let dir = fixture_dir();
        let source = dir.join("image.ppm");
        fs::write(&source, b"before").unwrap();
        let error = render_with_runner(
            &dir.join("imaginary-tool"),
            &source,
            RasterFormat::Ppm,
            192,
            1024,
            Duration::from_secs(1),
            &AtomicBool::new(false),
            |_, _, _, _, _| {
                #[cfg(windows)]
                {
                    assert!(fs::write(&source, b"after!").is_err());
                    return Err(io::Error::other("Source write blocked"));
                }
                #[cfg(not(windows))]
                {
                    fs::write(&source, b"after!")?;
                    Ok(Vec::new())
                }
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("Source"));
        #[cfg(windows)]
        assert_eq!(fs::read(&source).unwrap(), b"before");
        #[cfg(not(windows))]
        assert_eq!(fs::read(&source).unwrap(), b"after!");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn rejects_source_replaced_with_identical_bytes() {
        let dir = fixture_dir();
        let source = dir.join("image.ppm");
        let replacement = dir.join("replacement.ppm");
        fs::write(&source, b"identical").unwrap();
        fs::write(&replacement, b"identical").unwrap();
        let error = render_with_runner(
            &dir.join("imaginary-tool"),
            &source,
            RasterFormat::Ppm,
            192,
            1024,
            Duration::from_secs(1),
            &AtomicBool::new(false),
            |_, _, _, _, _| {
                #[cfg(windows)]
                {
                    assert!(fs::remove_file(&source).is_err());
                    assert!(fs::rename(&dir, dir.with_extension("moved")).is_err());
                    return Err(io::Error::other("Source replacement blocked"));
                }
                #[cfg(not(windows))]
                {
                    fs::remove_file(&source)?;
                    fs::rename(&replacement, &source)?;
                    Ok(Vec::new())
                }
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("Source"));
        assert_eq!(fs::read(&source).unwrap(), b"identical");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn fixture_sleep() {
        std::thread::sleep(Duration::from_millis(200));
    }
    #[test]
    fn timeout_stops_the_direct_child() {
        let args = ["--exact", "thumbnail::tests::fixture_sleep", "--nocapture"]
            .into_iter()
            .map(OsString::from)
            .collect::<Vec<_>>();
        let error = run_binary(
            &std::env::current_exe().unwrap(),
            &args,
            1024,
            Duration::from_millis(30),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}
