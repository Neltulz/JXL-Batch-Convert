//! Private bounded JPEG XR SDR decode protocol. No publication or IPC.
//! ICC is independently extracted from the JPEG XR container and compared
//! byte-for-byte with the native helper's PNG profile.
use crate::{icc_profile::validate_icc, source_identity::SourceSnapshot};
use serde::Deserialize;
use std::{
    io::{self, Read},
    path::Path,
    sync::atomic::AtomicBool,
    time::Duration,
};

const SOURCE_LIMIT: u64 = 64 * 1024 * 1024;
const PNG_LIMIT: usize = 40 * 1024 * 1024;
const ICC_LIMIT: usize = 1024 * 1024;
fn bad(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn u16le(bytes: &[u8], at: usize) -> io::Result<u16> {
    Ok(u16::from_le_bytes(
        bytes
            .get(at..at + 2)
            .ok_or_else(|| bad("Truncated JXR directory"))?
            .try_into()
            .unwrap(),
    ))
}
fn u32le(bytes: &[u8], at: usize) -> io::Result<u32> {
    Ok(u32::from_le_bytes(
        bytes
            .get(at..at + 4)
            .ok_or_else(|| bad("Truncated JXR directory"))?
            .try_into()
            .unwrap(),
    ))
}
fn container_profile_optional(bytes: &[u8]) -> io::Result<Option<&[u8]>> {
    if bytes.get(..4) != Some(b"II\xbc\x01") {
        return Err(bad("Unsupported JXR container"));
    }
    let offset = u32le(bytes, 4)? as usize;
    if !(8..=1024 * 1024).contains(&offset) {
        return Err(bad("Invalid JXR directory offset"));
    }
    let count = u16le(bytes, offset)? as usize;
    if count > 1024 {
        return Err(bad("JXR directory too large"));
    }
    let end = offset
        .checked_add(2 + count * 12)
        .ok_or_else(|| bad("Invalid JXR directory"))?;
    if u32le(bytes, end)? != 0 {
        return Err(bad("Multiple JXR directories unsupported"));
    }
    let mut profile = None;
    for i in 0..count {
        let at = offset + 2 + i * 12;
        let tag = u16le(bytes, at)?;
        if matches!(tag, 0x0112 | 0x8769 | 0x8825 | 0x02bc) {
            return Err(bad("JXR orientation or nested metadata requires review"));
        }
        if tag == 0x8773 {
            if profile.is_some() || u16le(bytes, at + 2)? != 7 {
                return Err(bad("Ambiguous JXR ICC profile"));
            }
            let length = u32le(bytes, at + 4)? as usize;
            let start = u32le(bytes, at + 8)? as usize;
            if !(128..=ICC_LIMIT).contains(&length) || start < end + 4 {
                return Err(bad("Invalid JXR ICC profile bounds"));
            }
            let value = bytes
                .get(
                    start
                        ..start
                            .checked_add(length)
                            .ok_or_else(|| bad("Invalid ICC bounds"))?,
                )
                .ok_or_else(|| bad("Truncated JXR ICC profile"))?;
            validate_icc(value)?;
            if &value[16..20] != b"RGB " || !matches!(&value[20..24], b"XYZ " | b"Lab ") {
                return Err(bad("Unsupported JXR ICC color model"));
            }
            profile = Some(value);
        }
    }
    Ok(profile)
}
fn container_profile(bytes: &[u8]) -> io::Result<&[u8]> {
    container_profile_optional(bytes)?.ok_or_else(|| bad("JXR has no embedded ICC profile"))
}
pub(crate) fn has_profile(
    source: &Path,
    expected: &crate::source_identity::SourceIdentity,
    cancel: &AtomicBool,
) -> io::Result<bool> {
    if std::fs::metadata(source)?.len() > SOURCE_LIMIT {
        return Err(bad("JXR source exceeds limit"));
    }
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if &snapshot.identity != expected || snapshot.identity.size > SOURCE_LIMIT {
        return Err(bad("JXR source changed since admission"));
    }
    let pin = snapshot.pin_read_only(cancel)?;
    let mut bytes = Vec::new();
    std::fs::File::open(source)?
        .take(SOURCE_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    let present = container_profile_optional(&bytes)?.is_some();
    pin.assert_unchanged(cancel)?;
    Ok(present)
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Metadata {
    width: u32,
    height: u32,
    source_width: u32,
    source_height: u32,
    color_mode: String,
}
pub struct ProfiledSdr {
    pub png: Vec<u8>,
    pub pixels: Vec<u8>,
    pub icc: Vec<u8>,
    pub width: u32,
    pub height: u32,
}
pub fn decode(
    source: &Path,
    helper: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<ProfiledSdr> {
    if !source.is_absolute()
        || !helper.is_absolute()
        || timeout.is_zero()
        || timeout > Duration::from_secs(120)
    {
        return Err(bad("Absolute paths required"));
    }
    if std::fs::metadata(source)?.len() > SOURCE_LIMIT {
        return Err(bad("JXR source exceeds limit"));
    }
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if snapshot.identity.size > SOURCE_LIMIT {
        return Err(bad("JXR source exceeds limit"));
    }
    let pin = snapshot.pin_read_only(cancel)?;
    let mut original = Vec::new();
    std::fs::File::open(source)?
        .take(SOURCE_LIMIT + 1)
        .read_to_end(&mut original)?;
    let expected = container_profile(&original)?.to_vec();
    let mut png = Vec::new();
    let stderr = crate::stage_process::run_to_sink_limited(
        helper,
        &[source.as_os_str().into(), "--full-icc".into()],
        &mut png,
        PNG_LIMIT as u64,
        cancel,
        timeout,
        512 * 1024 * 1024,
    )
    .map_err(|error| match error {
        crate::process_runner::ToolError::Cancelled => {
            io::Error::new(io::ErrorKind::Interrupted, error)
        }
        crate::process_runner::ToolError::TimedOut => {
            io::Error::new(io::ErrorKind::TimedOut, error)
        }
        crate::process_runner::ToolError::Failed { .. } => io::Error::new(
            io::ErrorKind::Unsupported,
            "JPEG XR profile, layout, alpha or precision requires review",
        ),
        other => io::Error::other(other),
    })?;
    pin.assert_unchanged(cancel)?;
    let meta: Metadata =
        serde_json::from_str(stderr.trim()).map_err(|_| bad("Invalid JXR helper metadata"))?;
    if meta.width == 0
        || meta.height == 0
        || meta.width != meta.source_width
        || meta.height != meta.source_height
        || u64::from(meta.width) * u64::from(meta.height) > 8_388_608
        || meta.color_mode != "embedded-icc"
    {
        return Err(bad("Unsupported JXR dimensions or color"));
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&png));
    decoder.set_limits(png::Limits { bytes: PNG_LIMIT });
    let mut reader = decoder.read_info().map_err(io::Error::other)?;
    let info = reader.info();
    if info.width != meta.width
        || info.height != meta.height
        || info.bit_depth != png::BitDepth::Eight
        || info.color_type != png::ColorType::Rgba
        || info.icc_profile.as_deref() != Some(expected.as_slice())
    {
        return Err(bad("JXR output profile or pixel layout differs"));
    }
    let expected_size = (meta.width as usize)
        .checked_mul(meta.height as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| bad("Invalid pixel size"))?;
    if reader.output_buffer_size() != expected_size {
        return Err(bad("Invalid JXR pixel size"));
    }
    let mut pixels = vec![0; expected_size];
    reader.next_frame(&mut pixels).map_err(io::Error::other)?;
    if pixels.chunks_exact(4).any(|p| p[3] != 255) {
        return Err(bad("JXR alpha requires review"));
    }
    pin.assert_unchanged(cancel)?;
    drop(reader);
    Ok(ProfiledSdr {
        png,
        pixels,
        icc: expected,
        width: meta.width,
        height: meta.height,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independently_extracts_icc_and_rejects_malformed_container() {
        let input = include_bytes!("../../tests/fixtures/jxr/profile8.jxr");
        assert_eq!(container_profile(input).unwrap().len(), 60960);
        let mut bad = input.to_vec();
        bad[14..18].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(container_profile(&bad).is_err());
        assert!(container_profile(include_bytes!("../../tests/fixtures/jxr/sdr8.jxr")).is_err());
    }
    #[test]
    fn real_profiled_sdr_preserves_independent_profile_and_reference_pixels() {
        let Some(helper) = std::env::var_os("JXL_JXR_ICC_TEST_HELPER") else {
            return;
        };
        let root = std::env::temp_dir().join(format!("jxl-icc-protocol-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.jxr");
        let original = include_bytes!("../../tests/fixtures/jxr/profile8.jxr");
        std::fs::write(&source, original).unwrap();
        let out = decode(
            &source,
            Path::new(&helper),
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!((out.width, out.height), (4, 2));
        assert_eq!(out.icc, container_profile(original).unwrap());
        assert_eq!(
            out.pixels,
            [
                17, 51, 85, 255, 119, 153, 187, 255, 221, 255, 33, 255, 67, 101, 135, 255, 169,
                203, 237, 255, 15, 49, 83, 255, 117, 151, 185, 255, 219, 253, 31, 255
            ]
        );
        assert!(!out.png.is_empty());
        assert_eq!(std::fs::read(&source).unwrap(), original);
        assert!(decode(
            &source,
            Path::new(&helper),
            &AtomicBool::new(true),
            Duration::from_secs(30)
        )
        .is_err());
        for (name, bytes) in [
            (
                "untagged.jxr",
                include_bytes!("../../tests/fixtures/jxr/sdr8.jxr").as_slice(),
            ),
            (
                "hdr.jxr",
                include_bytes!("../../tests/fixtures/jxr/hdr32.jxr").as_slice(),
            ),
        ] {
            let path = root.join(name);
            std::fs::write(&path, bytes).unwrap();
            assert!(decode(
                &path,
                Path::new(&helper),
                &AtomicBool::new(false),
                Duration::from_secs(30)
            )
            .is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
