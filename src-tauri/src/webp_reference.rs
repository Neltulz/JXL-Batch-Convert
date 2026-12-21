//! Private independent WebP RGB/RGBA reference, not an IPC endpoint.
//! The child runs with a Windows per-process commit limit. This does not cap
//! all memory-mapped allocations. Only narrow untagged still WebP is accepted.
use crate::{process_runner::run_raster_binary_limited, source_identity::SourceSnapshot};
use serde::Deserialize;
use std::{io, path::Path, sync::atomic::AtomicBool, time::Duration};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    width: u32,
    height: u32,
    alpha: bool,
}
pub struct WebpSamples {
    pub width: u32,
    pub height: u32,
    pub alpha: bool,
    pub pixels: Vec<u8>,
}

pub fn read(
    source: &Path,
    helper: &Path,
    assume_srgb: bool,
    cancel: &AtomicBool,
) -> io::Result<WebpSamples> {
    if !assume_srgb
        || !source.is_absolute()
        || !helper.is_absolute()
        || crate::image_signature::extension(source)? != "webp"
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Explicit sRGB assumption and valid paths required",
        ));
    }
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    let pin = snapshot.pin_read_only(cancel)?;
    let args = [source.as_os_str().into(), "--assume-srgb".into()];
    let (pixels, stderr) = run_raster_binary_limited(
        helper,
        &args,
        cancel,
        Duration::from_secs(30),
        48 * 1024 * 1024,
        512 * 1024 * 1024,
        None,
    )
    .map_err(|error| match error {
        crate::process_runner::ToolError::Cancelled => {
            io::Error::new(io::ErrorKind::Interrupted, "WebP decoding cancelled")
        }
        crate::process_runner::ToolError::TimedOut => {
            io::Error::new(io::ErrorKind::TimedOut, "WebP decoding timed out")
        }
        crate::process_runner::ToolError::Failed {
            code: Some(1),
            stderr,
            ..
        } if stderr.trim() == "Unsupported or invalid WebP" => io::Error::new(
            io::ErrorKind::Unsupported,
            "WebP requires an untagged static image",
        ),
        crate::process_runner::ToolError::Failed {
            code: Some(1),
            stderr,
            ..
        } if matches!(stderr.trim(),
            "Animated WebP conversion is not yet supported"
                | "WebP decoded samples exceed the 48 MiB verification limit") =>
        {
            io::Error::new(io::ErrorKind::Unsupported, stderr.trim().to_owned())
        }
        other => io::Error::other(other),
    })?;
    pin.assert_unchanged(cancel)?;
    let meta: Metadata = serde_json::from_str(stderr.trim())
        .map_err(|_| io::Error::other("Invalid WebP reference metadata"))?;
    let size = (meta.width as usize)
        .checked_mul(meta.height as usize)
        .and_then(|n| n.checked_mul(if meta.alpha { 4 } else { 3 }));
    if meta.width == 0
        || meta.height == 0
        || meta.width > 8192
        || meta.height > 8192
        || size != Some(pixels.len())
    {
        return Err(io::Error::other("Invalid WebP reference dimensions"));
    }
    Ok(WebpSamples {
        width: meta.width,
        height: meta.height,
        alpha: meta.alpha,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command, sync::atomic::Ordering};

    fn built_helper() -> std::path::PathBuf {
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target"));
        target.join("debug/webp_reference.exe")
    }

    #[test]
    fn real_webp_rgb_rgba_and_unsupported_profile() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let helper = built_helper();
        let magick = project.join("bin/imagemagick/magick.exe");
        assert!(helper.is_file(), "build webp_reference helper before tests");
        let root = std::env::temp_dir().join(format!("jxl-webp-ref-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("red.webp");
        assert!(Command::new(&magick)
            .args(["-size", "8x5", "xc:red", "-define", "webp:lossless=true"])
            .arg(&source)
            .status()
            .unwrap()
            .success());
        let before = fs::read(&source).unwrap();
        let cancel = AtomicBool::new(false);
        assert!(read(&source, &helper, false, &cancel).is_err());
        let result = read(&source, &helper, true, &cancel).unwrap();
        assert_eq!((result.width, result.height), (8, 5));
        assert!(result.pixels.chunks_exact(3).all(|p| p == [255, 0, 0]));
        assert_eq!(fs::read(&source).unwrap(), before);
        let identity = SourceSnapshot::capture(&source, &cancel)
            .unwrap()
            .identity
            .clone();
        let encoder = project.join("bin/cjxl.exe");
        let decoder = project.join("bin/djxl.exe");
        let inspector = project.join("bin/jxlinfo.exe");
        let tools = || crate::pixel_conversion::Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let converted = crate::pixel_conversion::convert_webp(
            &source,
            &root,
            &root.join("journal"),
            &root,
            tools(),
            &helper,
            true,
            &cancel,
            Duration::from_secs(60),
            &identity,
            None,
            &crate::pixel_conversion::PngEncoding::default(),
        )
        .unwrap();
        assert_eq!(fs::read(&source).unwrap(), before);
        drop(converted);
        assert!(crate::pixel_conversion::convert_webp(
            &source,
            &root,
            &root.join("journal"),
            &root,
            tools(),
            &helper,
            false,
            &cancel,
            Duration::from_secs(60),
            &identity,
            None,
            &crate::pixel_conversion::PngEncoding::default()
        )
        .is_err());
        cancel.store(true, Ordering::Relaxed);
        assert!(read(&source, &helper, true, &cancel).is_err());
        cancel.store(false, Ordering::Relaxed);
        let alpha = root.join("alpha.webp");
        assert!(Command::new(&magick)
            .args([
                "-size",
                "8x5",
                "xc:red",
                "-alpha",
                "set",
                "-channel",
                "A",
                "-evaluate",
                "set",
                "50%",
                "+channel",
                "-define",
                "webp:lossless=true"
            ])
            .arg(&alpha)
            .status()
            .unwrap()
            .success());
        let alpha_before = fs::read(&alpha).unwrap();
        assert!(read(&alpha, &helper, true, &cancel).unwrap().alpha);
        let alpha_identity = SourceSnapshot::capture(&alpha, &cancel)
            .unwrap()
            .identity
            .clone();
        for distance in [0.0, 1.5] {
            let mut settings = crate::pixel_conversion::PngEncoding::default()
                .encoder()
                .clone();
            settings.distance = distance;
            settings.effort = 5;
            if distance > 0.0 {
                settings.math_mode = "vardct".into();
            }
            let encoding = crate::pixel_conversion::PngEncoding::new(settings, 1).unwrap();
            let result = crate::pixel_conversion::convert_webp(
                &alpha,
                &root,
                &root.join("journal"),
                &root,
                tools(),
                &helper,
                true,
                &cancel,
                Duration::from_secs(60),
                &alpha_identity,
                None,
                &encoding,
            )
            .unwrap();
            assert_eq!(result.lossy, distance > 0.0);
            drop(result);
        }
        assert_eq!(fs::read(&alpha).unwrap(), alpha_before);
        let profile = root.join("profile.webp");
        assert!(Command::new(&magick)
            .args(["-size", "8x5", "xc:red", "-profile"])
            .arg(project.join("bin/imagemagick/sRGB.icc"))
            .arg(&profile)
            .status()
            .unwrap()
            .success());
        assert!(read(&profile, &helper, true, &cancel).is_err());
        let animated = root.join("animated.webp");
        assert!(Command::new(&magick)
            .args(["-size", "8x5", "xc:red", "xc:blue", "-loop", "0"])
            .arg(&animated)
            .status()
            .unwrap()
            .success());
        assert_eq!(
            read(&animated, &helper, true, &cancel).err().unwrap().to_string(),
            "Animated WebP conversion is not yet supported"
        );
        let malformed = root.join("malformed.webp");
        let mut broken = before.clone();
        broken.push(0);
        fs::write(&malformed, broken).unwrap();
        assert!(read(&malformed, &helper, true, &cancel).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn converts_static_image_above_the_old_twelve_mib_limit() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let root = std::env::temp_dir().join(format!("jxl-webp-large-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("large.webp");
        assert!(Command::new(project.join("bin/imagemagick/magick.exe"))
            .args(["-size", "2100x2100", "xc:red", "-define", "webp:lossless=true"])
            .arg(&source).status().unwrap().success());
        let cancel = AtomicBool::new(false);
        let before = fs::read(&source).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let samples = read(&source, &built_helper(), true, &cancel).unwrap();
        assert_eq!(samples.pixels.len(), 2100 * 2100 * 3);
        drop(samples);
        let converted = crate::pixel_conversion::convert_webp(
            &source, &root, &root.join("journal"), &root,
            crate::pixel_conversion::Tools {
                encoder: &project.join("bin/cjxl.exe"),
                decoder: &project.join("bin/djxl.exe"),
                inspector: &project.join("bin/jxlinfo.exe"),
            },
            &built_helper(), true, &cancel,
            Duration::from_secs(120), &snapshot.identity, None,
            &crate::pixel_conversion::PngEncoding::default(),
        ).unwrap();
        drop(converted);
        assert_eq!(fs::read(&source).unwrap(), before);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[ignore = "requires explicitly selected WebP sources"]
    fn selected_static_webps_convert_without_changing_sources() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let root = std::env::temp_dir().join(format!("jxl-selected-webp-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let cancel = AtomicBool::new(false);
        let paths = std::env::var_os("JXL_TEST_WEBPS").expect("WebP sources");
        for source in std::env::split_paths(&paths) {
            let before = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
            let converted = crate::pixel_conversion::convert_webp(
                &source, &root, &root.join("journal"), &root,
                crate::pixel_conversion::Tools {
                    encoder: &project.join("bin/cjxl.exe"),
                    decoder: &project.join("bin/djxl.exe"),
                    inspector: &project.join("bin/jxlinfo.exe"),
                },
                &built_helper(), true, &cancel, Duration::from_secs(180), &before, None,
                &crate::pixel_conversion::PngEncoding::default(),
            ).unwrap_or_else(|error| panic!("{}: {error}", source.display()));
            drop(converted);
            assert_eq!(SourceSnapshot::capture(&source, &cancel).unwrap().identity, before);
        }
        fs::remove_dir_all(root).unwrap();
    }
}
