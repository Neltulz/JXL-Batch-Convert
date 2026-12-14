//! Experimental 8-bit 4:4:4 sRGB HEIC reference with two independent decoders.
//! No conversion, filesystem mutation, source-action capability, or IPC.
use crate::{
    bmp_verify::BmpRgb,
    process_runner::{run_tool_binary_limited, ToolError},
    source_identity::SourceSnapshot,
};
use serde::Deserialize;
use std::{io, path::Path, sync::atomic::AtomicBool, time::Duration};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Meta {
    width: u32,
    height: u32,
}

pub fn read(
    source: &Path,
    helper: &Path,
    magick: &Path,
    accept_srgb: bool,
    cancel: &AtomicBool,
) -> io::Result<BmpRgb> {
    if !accept_srgb
        || ![source, helper, magick].iter().all(|p| p.is_absolute())
        || !source
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "heic" | "heif"))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Explicit sRGB confirmation and valid HEIC paths required",
        ));
    }
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    let pin = snapshot.pin_read_only(cancel)?;
    let map = |err| match err {
        ToolError::Cancelled => {
            io::Error::new(io::ErrorKind::Interrupted, "HEIC decoding cancelled")
        }
        ToolError::TimedOut => io::Error::new(io::ErrorKind::TimedOut, "HEIC decoding timed out"),
        ToolError::Failed {
            code: Some(1),
            stderr,
            ..
        } if stderr.trim() == "Unsupported or invalid HEIC" => io::Error::new(
            io::ErrorKind::Unsupported,
            "Unsupported HEIC metadata or layout",
        ),
        other => io::Error::other(other),
    };
    let (pixels, metadata) = run_tool_binary_limited(
        helper,
        &[source.as_os_str().into(), "--accept-srgb".into()],
        cancel,
        Duration::from_secs(30),
        12_000_000,
        512 * 1024 * 1024,
    )
    .map_err(map)?;
    let meta: Meta = serde_json::from_str(metadata.trim())
        .map_err(|_| io::Error::other("Invalid HEIC decoder metadata"))?;
    if meta.width == 0
        || meta.height == 0
        || u64::from(meta.width) * u64::from(meta.height) > 4_000_000
        || (meta.width as usize)
            .checked_mul(meta.height as usize)
            .and_then(|n| n.checked_mul(3))
            != Some(pixels.len())
    {
        return Err(io::Error::other("Invalid HEIC decoder dimensions"));
    }
    let (other, _) = run_tool_binary_limited(
        magick,
        &[
            source.as_os_str().into(),
            "-depth".into(),
            "8".into(),
            "rgb:-".into(),
        ],
        cancel,
        Duration::from_secs(30),
        12_000_000,
        512 * 1024 * 1024,
    )
    .map_err(map)?;
    pin.assert_unchanged(cancel)?;
    if pixels.len() != other.len()
        || pixels
            .iter()
            .zip(other.iter())
            .any(|(a, b)| a.abs_diff(*b) > 1)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Independent HEIC decoders disagree",
        ));
    }
    Ok(BmpRgb {
        width: meta.width,
        height: meta.height,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn independent_decoders_agree_for_444_and_reject_subsampled() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let helper = project.join("target/debug/heic_reference.exe");
        let magick = project.join("bin/imagemagick/magick.exe");
        assert!(helper.is_file(), "build heic_reference helper before tests");
        let root = std::env::temp_dir().join(format!("jxl-heic-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("444.heic");
        let subsampled = root.join("420.heic");
        fs::write(
            &source,
            include_bytes!("../../tests/fixtures/heic/chroma-444.heic"),
        )
        .unwrap();
        fs::write(
            &subsampled,
            include_bytes!("../../tests/fixtures/heic/basic-8bit-srgb.heic"),
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        let cancel = AtomicBool::new(false);
        assert!(read(&source, &helper, &magick, false, &cancel).is_err());
        let samples = read(&source, &helper, &magick, true, &cancel).unwrap();
        assert_eq!((samples.width, samples.height), (1280, 960));
        assert_eq!(samples.pixels.len(), 1280 * 960 * 3);
        assert!(read(&subsampled, &helper, &magick, true, &cancel).is_err());
        let encoder = project.join("bin/cjxl.exe");
        let decoder = project.join("bin/djxl.exe");
        let inspector = project.join("bin/jxlinfo.exe");
        let identity = SourceSnapshot::capture(&source, &cancel)
            .unwrap()
            .identity
            .clone();
        let converted = crate::pixel_conversion::convert_heic(
            &source,
            &root,
            &root.join("journal"),
            &root,
            crate::pixel_conversion::Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &helper,
            &magick,
            true,
            &cancel,
            Duration::from_secs(60),
            &identity,
            None,
            &crate::pixel_conversion::PngEncoding::default(),
        )
        .unwrap();
        assert!(!converted.lossy);
        drop(converted);
        assert_eq!(fs::read(&source).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }
}
