//! Private, explicitly assumed sRGB JPEG XR previews. No IPC or scratch files.
//! The native decoder runs under a per-process commit limit; this does not cap
//! every mapped allocation. Unsupported ICC, HDR and pixel formats fail closed.
use crate::{process_runner::run_tool_binary_limited, source_identity::SourceSnapshot};
use serde::Deserialize;
use std::{io, path::Path, sync::atomic::AtomicBool, time::Duration};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Metadata {
    width: u32,
    height: u32,
    source_width: u32,
    source_height: u32,
    color_mode: ColorMode,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ColorMode {
    EmbeddedIcc,
    AssumedSrgb,
}

pub struct Preview {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub color_mode: ColorMode,
}

pub fn render(
    source: &Path,
    helper: &Path,
    assume_srgb: bool,
    cancel: &AtomicBool,
) -> io::Result<Preview> {
    if !assume_srgb
        || !source.is_absolute()
        || !helper.is_absolute()
        || !source
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "jxr" | "wdp" | "hdp"))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Explicit sRGB assumption and valid paths required",
        ));
    }
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    let pin = source_snapshot.pin_read_only(cancel)?;
    let args = [source.as_os_str().into(), "--assume-srgb".into()];
    let (bytes, stderr) = run_tool_binary_limited(
        helper,
        &args,
        cancel,
        Duration::from_secs(30),
        1024 * 1024,
        256 * 1024 * 1024,
    )
    .map_err(|error| match error {
        crate::process_runner::ToolError::Cancelled => {
            io::Error::new(io::ErrorKind::Interrupted, "JPEG XR preview cancelled")
        }
        crate::process_runner::ToolError::TimedOut => {
            io::Error::new(io::ErrorKind::TimedOut, "JPEG XR preview timed out")
        }
        other => io::Error::other(other),
    })?;
    pin.assert_unchanged(cancel)?;
    let meta: Metadata = serde_json::from_str(stderr.trim())
        .map_err(|_| io::Error::other("Invalid preview metadata"))?;
    if meta.width == 0
        || meta.height == 0
        || meta.width > 192
        || meta.height > 192
        || meta.source_width < meta.width
        || meta.source_height < meta.height
        || u64::from(meta.source_width) * u64::from(meta.source_height) > 16_000_000
    {
        return Err(io::Error::other("Invalid preview dimensions"));
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_limits(png::Limits { bytes: 1024 * 1024 });
    let mut reader = decoder.read_info().map_err(io::Error::other)?;
    let info = reader.info();
    if info.width != meta.width
        || info.height != meta.height
        || info.color_type != png::ColorType::Rgba
        || info.bit_depth != png::BitDepth::Eight
        || info.icc_profile.is_some()
    {
        return Err(io::Error::other("Unexpected preview PNG"));
    }
    let size = reader.output_buffer_size();
    if size != meta.width as usize * meta.height as usize * 4 {
        return Err(io::Error::other("Unexpected preview size"));
    }
    let mut pixels = vec![0; size];
    reader.next_frame(&mut pixels).map_err(io::Error::other)?;
    let mut result = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut result, meta.width, meta.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .write_header()
            .map_err(io::Error::other)?
            .write_image_data(&pixels)
            .map_err(io::Error::other)?;
    }
    if result.len() > 256 * 1024 {
        return Err(io::Error::other("Preview output exceeds limit"));
    }
    Ok(Preview {
        png: result,
        width: meta.width,
        height: meta.height,
        color_mode: meta.color_mode,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn sdr_and_profiled_preview_match_independent_reference_and_hdr_is_rejected() {
        let root = std::env::temp_dir().join(format!("jxl-jxr-preview-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let helper = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/jxr-preview.exe");
        assert!(helper.is_file(), "build the private preview helper first");
        for (name, bytes, supported) in [
            (
                "sdr",
                include_bytes!("../../tests/fixtures/jxr/sdr8.jxr").as_slice(),
                true,
            ),
            (
                "hdr",
                include_bytes!("../../tests/fixtures/jxr/hdr32.jxr").as_slice(),
                false,
            ),
            (
                "profile",
                include_bytes!("../../tests/fixtures/jxr/profile8.jxr").as_slice(),
                true,
            ),
        ] {
            let source = root.join(format!("{name}.jxr"));
            fs::write(&source, bytes).unwrap();
            assert!(render(&source, &helper, false, &AtomicBool::new(false)).is_err());
            let result = render(&source, &helper, true, &AtomicBool::new(false));
            if supported {
                let preview = result.unwrap();
                assert_eq!(
                    preview.color_mode,
                    if name == "profile" {
                        ColorMode::EmbeddedIcc
                    } else {
                        ColorMode::AssumedSrgb
                    }
                );
                assert!(preview.width <= 192 && preview.height <= 192 && !preview.png.is_empty());
                assert_eq!((preview.width, preview.height), (4, 2));
                let mut reader = png::Decoder::new(std::io::Cursor::new(&preview.png))
                    .read_info()
                    .unwrap();
                assert!(reader.info().srgb.is_some());
                assert!(reader.info().icc_profile.is_none());
                let mut pixels = vec![0; reader.output_buffer_size()];
                reader.next_frame(&mut pixels).unwrap();
                // Reference values: LittleCMS transform of independently decoded
                // profile8 fixture, using the embedded ICC to standard sRGB.
                let profile_reference = [
                    [0, 44, 84],
                    [115, 149, 187],
                    [229, 238, 0],
                    [58, 95, 134],
                    [165, 199, 237],
                    [0, 42, 82],
                    [113, 147, 185],
                    [226, 236, 0],
                ];
                for (index, pixel) in pixels.chunks_exact(4).enumerate() {
                    for channel in 0..3 {
                        let expected = if name == "profile" {
                            profile_reference[index][channel]
                        } else {
                            ((index * 3 + channel) * 17) as u8
                        };
                        assert!(
                            pixel[channel].abs_diff(expected)
                                <= if name == "profile" { 1 } else { 0 },
                            "{name} pixel {index} channel {channel}"
                        );
                    }
                    assert_eq!(pixel[3], 255);
                }
            } else {
                assert!(result.is_err());
            }
            assert_eq!(fs::read(&source).unwrap(), bytes);
        }
        // Replace a nonessential resolution tag with TIFF orientation=6 in a
        // disposable fixture; the helper must not silently show it unrotated.
        let mut oriented = include_bytes!("../../tests/fixtures/jxr/sdr8.jxr").to_vec();
        oriented[0x46..0x52].copy_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        let source = root.join("oriented.jxr");
        fs::write(&source, &oriented).unwrap();
        let error = render(&source, &helper, true, &AtomicBool::new(false))
            .err()
            .unwrap();
        assert!(error.to_string().contains("orientation"));
        assert_eq!(fs::read(&source).unwrap(), oriented);
        let mut invalid_profile = include_bytes!("../../tests/fixtures/jxr/profile8.jxr").to_vec();
        invalid_profile[134..166].fill(0);
        let source = root.join("invalid-profile.jxr");
        fs::write(&source, &invalid_profile).unwrap();
        assert!(render(&source, &helper, true, &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read(&source).unwrap(), invalid_profile);
        let source = root.join("catalog.jxr");
        fs::write(
            &source,
            include_bytes!("../../tests/fixtures/jxr/profile8.jxr"),
        )
        .unwrap();
        let catalog = crate::drop_intake::DropState::default();
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&[source.clone()], &[]),
            &catalog,
        )
        .unwrap();
        let intake = serde_json::to_value(intake).unwrap();
        let id = intake["files"][0]["id"].as_str().unwrap();
        assert!(crate::jxr_preview_adapter::inspect(
            &catalog,
            id,
            &helper,
            false,
            &AtomicBool::new(false)
        )
        .is_err());
        assert!(crate::jxr_preview_adapter::inspect(
            &catalog,
            &uuid::Uuid::new_v4().to_string(),
            &helper,
            true,
            &AtomicBool::new(false)
        )
        .is_err());
        assert!(crate::jxr_preview_adapter::inspect(
            &catalog,
            id,
            &helper,
            true,
            &AtomicBool::new(true)
        )
        .is_err());
        let choices = crate::jxr_preview_adapter::inspect(
            &catalog,
            id,
            &helper,
            true,
            &AtomicBool::new(false),
        )
        .unwrap();
        let choices = serde_json::to_value(choices).unwrap();
        assert_eq!(choices[0]["interpretation"], "srgb");
        assert!(choices[0]["previewNote"].as_str().unwrap().contains("ICC"));
        assert_eq!(
            choices[0]["sourceIdentity"],
            serde_json::to_value(
                SourceSnapshot::capture(&source, &AtomicBool::new(false))
                    .unwrap()
                    .identity
            )
            .unwrap()
        );
        let untagged = root.join("untagged.jxr");
        fs::write(
            &untagged,
            include_bytes!("../../tests/fixtures/jxr/sdr8.jxr"),
        )
        .unwrap();
        let intake =
            crate::drop_intake::build_result(crate::catalog::discover(&[untagged], &[]), &catalog)
                .unwrap();
        let intake = serde_json::to_value(intake).unwrap();
        let untagged_id = intake["files"][0]["id"].as_str().unwrap();
        let result = crate::jxr_preview_adapter::inspect(
            &catalog,
            untagged_id,
            &helper,
            true,
            &AtomicBool::new(false),
        )
        .unwrap();
        let result = serde_json::to_value(result).unwrap();
        assert!(result[0]["previewNote"]
            .as_str()
            .unwrap()
            .contains("explicitly assumed"));
        fs::remove_dir_all(root).unwrap();
    }
}
