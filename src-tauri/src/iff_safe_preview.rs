//! Private, narrowly supported IFF preview path without OIIO scratch writes.
//! Only independently parsed RGB8 and explicit-association RGBA16 subsets are
//! accepted; no IPC or file actions.
//! Failed/cancelled stages are retained with ownership records for review.
use crate::{
    encoder_arguments::{encoder_arguments, EncoderSettings},
    iff_inspection::IffColor,
    output_transaction::StagedOutput,
    source_identity::SourceSnapshot,
};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const INPUT_LIMIT: usize = 16 * 1024 * 1024;
const CANDIDATE_LIMIT: u64 = 64 * 1024 * 1024;
pub struct Tools<'a> {
    pub encoder: &'a Path,
    pub decoder: &'a Path,
    pub inspector: &'a Path,
}
pub struct Preview {
    pub interpretation: IffColor,
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaAssociation {
    Straight,
    Premultiplied,
}
#[derive(Clone, Copy)]
enum InputMode {
    Rgb8,
    Rgba16(AlphaAssociation),
}

struct BoundedBuffer(Vec<u8>);
impl io::Write for BoundedBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > INPUT_LIMIT.saturating_sub(self.0.len()) {
            return Err(io::Error::other("IFF input PNG exceeds preview limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn rgba16_png(
    mut image: crate::iff_rgb_verify::Rgba16Image,
    alpha: AlphaAssociation,
) -> io::Result<Vec<u8>> {
    if alpha == AlphaAssociation::Premultiplied {
        for pixel in image.rgba_be.chunks_exact_mut(8) {
            let a = u16::from_be_bytes([pixel[6], pixel[7]]) as u64;
            for at in [0, 2, 4] {
                let value = u16::from_be_bytes([pixel[at], pixel[at + 1]]) as u64;
                let straight = if a == 0 {
                    0
                } else {
                    ((value * 65535 + a / 2) / a).min(65535) as u16
                };
                pixel[at..at + 2].copy_from_slice(&straight.to_be_bytes());
            }
        }
    }
    let mut out = BoundedBuffer(Vec::new());
    {
        let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Sixteen);
        encoder
            .write_header()
            .map_err(io::Error::other)?
            .write_image_data(&image.rgba_be)
            .map_err(io::Error::other)?;
    }
    Ok(out.0)
}
fn verify_display_alpha(
    display: &[u8],
    width: u32,
    height: u32,
    expected: &[u16],
) -> io::Result<()> {
    let decoder = png::Decoder::new_with_limits(
        std::io::Cursor::new(display),
        png::Limits {
            bytes: 64 * 1024 * 1024,
        },
    );
    let mut reader = decoder.read_info().map_err(io::Error::other)?;
    let info = reader.info();
    if info.width != width
        || info.height != height
        || info.color_type != png::ColorType::Rgba
        || info.bit_depth != png::BitDepth::Eight
        || expected.len() != width as usize * height as usize
        || reader.output_buffer_size() > 64 * 1024 * 1024
    {
        return Err(io::Error::other("IFF preview alpha layout changed"));
    }
    let mut data = vec![0; reader.output_buffer_size()];
    reader.next_frame(&mut data).map_err(io::Error::other)?;
    for (pixel, alpha) in data.chunks_exact(4).zip(expected) {
        let scaled = (u32::from(*alpha) + 128) / 257;
        if u32::from(pixel[3]).abs_diff(scaled) > 1 {
            return Err(io::Error::other("IFF preview alpha changed"));
        }
    }
    Ok(())
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "IFF preview timed out"))
}

/// `scratch` is a trusted app-owned existing directory. A hard 16 MiB input,
/// 64 MiB candidate and 16 MiB display cap applies before allocating/writing.
pub fn render(
    source: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    settings: &EncoderSettings,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<Vec<Preview>> {
    render_mode(
        source,
        scratch,
        tools,
        settings,
        cancel,
        timeout,
        InputMode::Rgb8,
    )
}

/// Alpha association is mandatory; neither interpretation is inferred from IFF.
pub fn render_rgba16(
    source: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    settings: &EncoderSettings,
    alpha: AlphaAssociation,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<Vec<Preview>> {
    render_mode(
        source,
        scratch,
        tools,
        settings,
        cancel,
        timeout,
        InputMode::Rgba16(alpha),
    )
}

fn render_mode(
    source: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    settings: &EncoderSettings,
    cancel: &AtomicBool,
    timeout: Duration,
    mode: InputMode,
) -> io::Result<Vec<Preview>> {
    if ![
        source,
        scratch,
        tools.encoder,
        tools.decoder,
        tools.inspector,
    ]
    .iter()
    .all(|p| p.is_absolute())
        || scratch.to_str().is_none()
        || timeout.is_zero()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid IFF preview request",
        ));
    }
    let _root = crate::output_commit::journal_io::LockedDirectory::open(scratch)?;
    let _admission = crate::iff_preview_quota::acquire(scratch)?;
    let scratch = _admission.path();
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::other("Invalid deadline"))?;
    if std::fs::metadata(source)?.len() > INPUT_LIMIT as u64 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "IFF exceeds narrow preview size limit",
        ));
    }
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    let source_pin = source_snapshot.pin_read_only(cancel)?;
    if source_snapshot.identity.size > INPUT_LIMIT as u64 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "IFF exceeds narrow preview size limit",
        ));
    }
    let mut bytes = Vec::new();
    File::open(source)?
        .take(INPUT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    let mut alpha_expected = None;
    let input_bytes = match mode {
        InputMode::Rgb8 => {
            let image = crate::iff_rgb_verify::decode(&bytes).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    "IFF layout requires broader preview support",
                )
            })?;
            let mut ppm = format!("P6\n{} {}\n255\n", image.width, image.height).into_bytes();
            if image.rgb.len() > INPUT_LIMIT.saturating_sub(ppm.len()) {
                return Err(io::Error::other("IFF decoded samples exceed preview limit"));
            }
            ppm.extend_from_slice(&image.rgb);
            ppm
        }
        InputMode::Rgba16(alpha) => {
            let image = crate::iff_rgb_verify::decode_rgba16(&bytes).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    "IFF layout requires broader preview support",
                )
            })?;
            alpha_expected = Some((
                image.width,
                image.height,
                image
                    .rgba_be
                    .chunks_exact(8)
                    .map(|p| u16::from_be_bytes([p[6], p[7]]))
                    .collect::<Vec<_>>(),
            ));
            rgba16_png(image, alpha)?
        }
    };
    source_pin.assert_unchanged(cancel)?;
    let input = StagedOutput::create(
        scratch,
        &scratch.join(format!("iff-input-journal-{}", uuid::Uuid::new_v4())),
    )?;
    input.write_bounded(&input_bytes, INPUT_LIMIT, cancel)?;
    let input_verified = input.capture_after_encoding(cancel)?;
    use sha2::{Digest, Sha256};
    if input_verified.identity().sha256 != format!("{:x}", Sha256::digest(&input_bytes)) {
        return Err(io::Error::other("IFF input stage content changed"));
    }
    let input_snapshot = SourceSnapshot::capture(input.path(), cancel)?;
    if &input_snapshot.identity != input_verified.identity() {
        return Err(io::Error::other("IFF input stage changed"));
    }
    let input_pin = input_snapshot.pin_read_only(cancel)?;
    let mut settings = settings.clone();
    settings.keep_invisible = true;
    settings.alpha_distance = 0.0;
    let mut previews = Vec::new();
    for interpretation in [IffColor::Srgb, IffColor::LinearSrgb, IffColor::AcesCg] {
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "IFF preview cancelled",
            ));
        }
        let candidate = StagedOutput::create(
            scratch,
            &scratch.join(format!("iff-candidate-journal-{}", uuid::Uuid::new_v4())),
        )?;
        let mut args = encoder_arguments(input.path(), Path::new("-"), &settings, 1, false)
            .into_iter()
            .map(Into::into)
            .collect::<Vec<std::ffi::OsString>>();
        args.extend([
            "-x".into(),
            format!("color_space={}", interpretation.encoding()).into(),
        ]);
        crate::stage_process::run_to_stage(
            tools.encoder,
            &args,
            &candidate,
            CANDIDATE_LIMIT,
            cancel,
            remaining(deadline)?,
        )
        .map_err(io::Error::other)?;
        let verified = candidate.capture_after_encoding(cancel)?;
        let snapshot = SourceSnapshot::capture(candidate.path(), cancel)?;
        if &snapshot.identity != verified.identity() {
            return Err(io::Error::other("IFF candidate stage changed"));
        }
        let pin = snapshot.pin_read_only(cancel)?;
        crate::iff_output::inspect_jxl(
            candidate.path(),
            tools.inspector,
            interpretation,
            cancel,
            remaining(deadline)?,
        )?;
        let display = crate::process_runner::run_tool_binary(
            tools.decoder,
            &[
                candidate.path().as_os_str().into(),
                "-".into(),
                "--output_format=png".into(),
                "--display_nits=203".into(),
                "--color_space=RGB_D65_SRG_Rel_SRG".into(),
                "--bits_per_sample=8".into(),
                "--num_threads=1".into(),
            ],
            cancel,
            remaining(deadline)?,
            INPUT_LIMIT,
        )
        .map_err(io::Error::other)?;
        if let Some((width, height, expected)) = &alpha_expected {
            verify_display_alpha(&display, *width, *height, expected)?;
        }
        let (png, width, height) =
            crate::exr_previews::resize_display_png_to(&display, 1024, 8 * 1024 * 1024)?;
        pin.assert_unchanged(cancel)?;
        input_pin.assert_unchanged(cancel)?;
        source_pin.assert_unchanged(cancel)?;
        let identity = snapshot.identity.clone();
        drop(pin);
        drop(snapshot);
        drop(verified);
        crate::iff_preview_cleanup::candidate(&candidate, &identity)?;
        previews.push(Preview {
            interpretation,
            png,
            width,
            height,
        });
    }
    let identity = input_snapshot.identity.clone();
    drop(input_pin);
    drop(input_snapshot);
    drop(input_verified);
    crate::iff_preview_cleanup::candidate(&input, &identity)?;
    source_pin.assert_unchanged(cancel)?;
    Ok(previews)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn assert_preview_cleanup(root: &Path) {
        for entry in fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                assert_eq!(path.file_name().unwrap(), ".jxl-preview-cache");
                for child in fs::read_dir(path).unwrap() {
                    let child = child.unwrap().path();
                    if child.is_dir() {
                        assert_eq!(fs::read_dir(child).unwrap().count(), 0);
                    } else {
                        assert_eq!(child.file_name().unwrap(), ".iff-preview.lock");
                    }
                }
            } else {
                assert_ne!(path.extension().and_then(|e| e.to_str()), Some("jxl"));
            }
        }
    }
    #[test]
    fn rgba16_preview_requires_explicit_alpha_and_preserves_alpha() {
        let root = std::env::temp_dir().join(format!("jxl-safe-iff16-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let png = root.join("input.png");
        let source = root.join("source.iff");
        let values: [u16; 16] = [
            0x1234, 0x3456, 0x789a, 0xcdef, 0x0123, 0x4567, 0x89ab, 0xfedc, 0x1357, 0x2468, 0x369a,
            0xeeee, 0x2345, 0x1555, 0x1777, 0x7bbb,
        ];
        let samples: Vec<u8> = values.into_iter().flat_map(u16::to_be_bytes).collect();
        {
            let mut encoder = png::Encoder::new(File::create(&png).unwrap(), 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Sixteen);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&samples)
                .unwrap();
        }
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (oiio, encoder, decoder, inspector) = (
            bin.join("oiiotool.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        crate::process_runner::run_tool(
            &oiio,
            &[
                "--no-autopremult".into(),
                png.as_os_str().into(),
                "-d".into(),
                "uint16".into(),
                "--compression".into(),
                "none".into(),
                "-o".into(),
                source.as_os_str().into(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        assert_eq!(
            crate::iff_rgb_verify::decode_rgba16(&original)
                .unwrap()
                .rgba_be,
            samples
        );
        let settings: EncoderSettings = serde_json::from_value(
            serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap(),
        )
        .unwrap();
        let tools = || Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let straight = render_rgba16(
            &source,
            &root,
            tools(),
            &settings,
            AlphaAssociation::Straight,
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let premultiplied = render_rgba16(
            &source,
            &root,
            tools(),
            &settings,
            AlphaAssociation::Premultiplied,
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(straight.len(), 3);
        assert_eq!(premultiplied.len(), 3);
        assert_ne!(straight[0].png, premultiplied[0].png);
        assert_ne!(straight[0].png, straight[1].png);
        assert_eq!(fs::read(&source).unwrap(), original);
        assert!(render_rgba16(
            &source,
            &root,
            tools(),
            &settings,
            AlphaAssociation::Straight,
            &AtomicBool::new(true),
            Duration::from_secs(30)
        )
        .is_err());
        let mut unsupported = original.clone();
        unsupported[43] = 1;
        fs::write(&source, unsupported).unwrap();
        assert_eq!(
            render_rgba16(
                &source,
                &root,
                tools(),
                &settings,
                AlphaAssociation::Straight,
                &AtomicBool::new(false),
                Duration::from_secs(30)
            )
            .err()
            .unwrap()
            .kind(),
            io::ErrorKind::Unsupported
        );
        assert_preview_cleanup(&root);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unassociation_is_explicit_and_zero_alpha_is_defined_for_preview() {
        let source = crate::iff_rgb_verify::Rgba16Image {
            width: 2,
            height: 1,
            rgba_be: [
                0x20, 0x00, 0x10, 0x00, 0x08, 0x00, 0x80, 0x00, 0xff, 0xff, 0x12, 0x34, 0x56, 0x78,
                0, 0,
            ]
            .to_vec(),
        };
        let png = rgba16_png(source, AlphaAssociation::Premultiplied).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut bytes = vec![0; reader.output_buffer_size()];
        reader.next_frame(&mut bytes).unwrap();
        assert_eq!(&bytes[0..2], &[0x40, 0]);
        assert_eq!(&bytes[6..8], &[0x80, 0]);
        assert_eq!(&bytes[8..16], &[0; 8]);
    }
    #[test]
    fn alpha_verification_rejects_changed_samples_and_missing_alpha() {
        fn make(color: png::ColorType, samples: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            {
                let mut encoder = png::Encoder::new(&mut out, 1, 1);
                encoder.set_color(color);
                encoder.set_depth(png::BitDepth::Eight);
                encoder
                    .write_header()
                    .unwrap()
                    .write_image_data(samples)
                    .unwrap();
            }
            out
        }
        let rgba = make(png::ColorType::Rgba, &[10, 20, 30, 128]);
        assert!(verify_display_alpha(&rgba, 1, 1, &[0x8080]).is_ok());
        assert!(verify_display_alpha(&rgba, 1, 1, &[0x1010]).is_err());
        assert!(
            verify_display_alpha(&make(png::ColorType::Rgb, &[10, 20, 30]), 1, 1, &[0xffff])
                .is_err()
        );
    }
    #[test]
    fn real_rgb8_preview_is_bounded_and_cleans_owned_stages() {
        let root = std::env::temp_dir().join(format!("jxl-safe-iff-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let ppm = root.join("source.ppm");
        let source = root.join("source.iff");
        let mut bytes = b"P6\n2 2\n255\n".to_vec();
        bytes.extend([32, 64, 128, 64, 128, 192, 128, 32, 64, 192, 128, 64]);
        fs::write(&ppm, bytes).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (oiio, encoder, decoder, inspector) = (
            bin.join("oiiotool.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        crate::process_runner::run_tool(
            &oiio,
            &[
                ppm.as_os_str().into(),
                "-d".into(),
                "uint8".into(),
                "--compression".into(),
                "none".into(),
                "-o".into(),
                source.as_os_str().into(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        let settings: EncoderSettings = serde_json::from_value(
            serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap(),
        )
        .unwrap();
        let tools = || Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        let previews = render(
            &source,
            &root,
            tools(),
            &settings,
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(previews.len(), 3);
        assert!(previews
            .iter()
            .all(|p| p.width == 2 && p.height == 2 && p.png.starts_with(b"\x89PNG\r\n\x1a\n")));
        assert_ne!(previews[0].png, previews[1].png);
        assert_eq!(fs::read(&source).unwrap(), original);
        assert_preview_cleanup(&root);
        assert!(render(
            &source,
            &root,
            tools(),
            &settings,
            &AtomicBool::new(true),
            Duration::from_secs(30)
        )
        .is_err());
        let missing_inspector = bin.join("missing-inspector.exe");
        assert!(render(
            &source,
            &root,
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &missing_inspector
            },
            &settings,
            &AtomicBool::new(false),
            Duration::from_secs(30)
        )
        .is_err());
        assert_eq!(fs::read(&source).unwrap(), original);
        assert!(fs::read_dir(root.join(".jxl-preview-cache"))
            .unwrap()
            .any(
                |entry| entry.unwrap().path().extension().and_then(|e| e.to_str()) == Some("jxl")
            ));
        fs::write(&source, b"unsupported").unwrap();
        assert_eq!(
            render(
                &source,
                &root,
                tools(),
                &settings,
                &AtomicBool::new(false),
                Duration::from_secs(30)
            )
            .err()
            .unwrap()
            .kind(),
            io::ErrorKind::Unsupported
        );
        fs::OpenOptions::new()
            .write(true)
            .open(&source)
            .unwrap()
            .set_len(INPUT_LIMIT as u64 + 1)
            .unwrap();
        assert_eq!(
            render(
                &source,
                &root,
                tools(),
                &settings,
                &AtomicBool::new(false),
                Duration::from_secs(30)
            )
            .err()
            .unwrap()
            .kind(),
            io::ErrorKind::Unsupported
        );
        fs::remove_dir_all(root).unwrap();
    }
}
