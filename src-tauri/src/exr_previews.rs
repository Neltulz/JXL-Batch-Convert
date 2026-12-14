//! Private EXR candidate previews; not an IPC endpoint. EXR's nonlinear sRGB
//! interpretation is not yet supported by the validated EXR preparation path.
//! Complex channel/layer metadata is rejected by that path. Scratch is retained.
//!
//! Nonlinear sRGB must not be produced by merely relabeling the current linear
//! intermediate: RGB preparation assumes a linear PFM/JXL, RGBA preparation
//! writes a linear-tagged JXL, and the output verifier requires linear EXR
//! metadata. Supporting this candidate requires an explicit encoded-sRGB
//! transfer path with out-of-range float and alpha policy, independent decoded
//! sample comparison, correct sRGB output metadata, and tests for tagged and
//! untagged/layered inputs. Until then the candidate returns Unsupported.
use crate::{
    encoder_arguments::{encoder_arguments, EncoderSettings},
    exr_decode,
    exr_inspection::LinearColor,
    exr_output,
    process_runner::{run_tool, run_tool_binary},
    source_identity::SourceSnapshot,
};
use std::{
    io::{self, Read},
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Candidate {
    Srgb,
    LinearSrgb,
    AcesCg,
}
pub struct Tools<'a> {
    pub helper: &'a Path,
    pub oiio: &'a Path,
    pub magick: &'a Path,
    pub encoder: &'a Path,
    pub decoder: &'a Path,
    pub inspector: &'a Path,
}
pub struct Preview {
    pub candidate: Candidate,
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "EXR preview timed out"))
}

/// Resize the bounded decoder stdout directly, without a replaceable scratch
/// image. Only explicitly sRGB RGB/RGBA 8-bit output is accepted.
fn resize_display_png(bytes: &[u8]) -> io::Result<(Vec<u8>, u32, u32)> {
    resize_display_png_to(bytes, 192, 256 * 1024)
}

pub(crate) fn resize_display_png_to(
    bytes: &[u8],
    max_dimension: u32,
    max_bytes: usize,
) -> io::Result<(Vec<u8>, u32, u32)> {
    if max_dimension == 0 || max_dimension > 1024 || max_bytes == 0 || max_bytes > 8 * 1024 * 1024 {
        return Err(io::Error::other("Invalid preview limits"));
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_limits(png::Limits {
        bytes: 64 * 1024 * 1024,
    });
    let mut reader = decoder
        .read_info()
        .map_err(|_| io::Error::other("Invalid display PNG"))?;
    let info = reader.info();
    let channels = match info.color_type {
        png::ColorType::Rgb => 3usize,
        png::ColorType::Rgba => 4usize,
        _ => return Err(io::Error::other("Unsupported display PNG channels")),
    };
    if info.bit_depth != png::BitDepth::Eight
        || info.srgb.is_none()
        || info.icc_profile.is_some()
        || info.width == 0
        || info.height == 0
        || u64::from(info.width) * u64::from(info.height) > 16 * 1024 * 1024
    {
        return Err(io::Error::other(
            "Unsupported display PNG metadata or dimensions",
        ));
    }
    let (width, height) = (info.width, info.height);
    let size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(channels))
        .filter(|v| *v <= 64 * 1024 * 1024)
        .ok_or_else(|| io::Error::other("Display PNG exceeds budget"))?;
    if reader.output_buffer_size() != size {
        return Err(io::Error::other("Unexpected display PNG size"));
    }
    let mut pixels = vec![0u8; size];
    reader
        .next_frame(&mut pixels)
        .map_err(|_| io::Error::other("Cannot decode display PNG"))?;
    let longest = width.max(height);
    let out_width = if longest <= max_dimension {
        width
    } else {
        ((u64::from(width) * u64::from(max_dimension) + u64::from(longest) / 2)
            / u64::from(longest))
        .max(1) as u32
    };
    let out_height = if longest <= max_dimension {
        height
    } else {
        ((u64::from(height) * u64::from(max_dimension) + u64::from(longest) / 2)
            / u64::from(longest))
        .max(1) as u32
    };
    let mut scaled = vec![0u8; out_width as usize * out_height as usize * channels];
    for y in 0..out_height {
        for x in 0..out_width {
            let sx = (u64::from(x) * u64::from(width) / u64::from(out_width)) as usize;
            let sy = (u64::from(y) * u64::from(height) / u64::from(out_height)) as usize;
            let from = (sy * width as usize + sx) * channels;
            let to = (y as usize * out_width as usize + x as usize) * channels;
            scaled[to..to + channels].copy_from_slice(&pixels[from..from + channels]);
        }
    }
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, out_width, out_height);
        encoder.set_color(if channels == 4 {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        });
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .write_header()
            .map_err(io::Error::other)?
            .write_image_data(&scaled)
            .map_err(io::Error::other)?;
    }
    if png_bytes.len() > max_bytes {
        return Err(io::Error::other("Preview PNG exceeds budget"));
    }
    Ok((png_bytes, out_width, out_height))
}

pub fn render(
    source: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    candidate: Candidate,
    settings: &EncoderSettings,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<Preview> {
    let color = match candidate {
        Candidate::Srgb => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Nonlinear sRGB EXR preview is not yet verified",
            ))
        }
        Candidate::LinearSrgb => LinearColor::Srgb,
        Candidate::AcesCg => LinearColor::AcesCg,
    };
    if timeout.is_zero()
        || ![
            source,
            scratch,
            tools.helper,
            tools.oiio,
            tools.magick,
            tools.encoder,
            tools.decoder,
            tools.inspector,
        ]
        .iter()
        .all(|p| p.is_absolute())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid EXR preview request",
        ));
    }
    let _guard = crate::output_commit::journal_io::LockedDirectory::open(scratch)?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::other("Invalid deadline"))?;
    let source_snapshot = SourceSnapshot::capture(source, cancel)?;
    if source_snapshot.identity.size > 1024 * 1024 * 1024 {
        return Err(io::Error::other("EXR preview source exceeds 1 GiB"));
    }
    let mut header_bytes = Vec::new();
    std::fs::File::open(source)?
        .take(1024 * 1024)
        .read_to_end(&mut header_bytes)?;
    let header = crate::exr_inspection::inspect_header(&header_bytes, Some(color), None)
        .map_err(|e| io::Error::other(format!("EXR inspection failed: {e:?}")))?;
    if header.color != color {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Embedded EXR color metadata conflicts with the requested preview interpretation",
        ));
    }
    if u64::from(header.width) * u64::from(header.height) > 16 * 1024 * 1024 {
        return Err(io::Error::other("EXR preview exceeds 16 megapixels"));
    }
    let estimate = crate::resource_estimate::estimate(
        source_snapshot.identity.size,
        512,
        Some(crate::resource_estimate::ImageDimensions {
            width: header.width.into(),
            height: header.height.into(),
            frames: 1,
        }),
    )
    .map_err(io::Error::other)?;
    let none = crate::resource_estimate::JobResources {
        memory_bytes: 0,
        temporary_bytes: 0,
        output_bytes: 0,
    };
    crate::resource_monitor::probe_resources(
        scratch,
        scratch,
        estimate,
        none,
        crate::resource_monitor::ResourceReserves::default(),
    )?;
    source_snapshot.assert_unchanged(cancel)?;
    let prepared = exr_decode::prepare_exr(
        source,
        scratch,
        exr_decode::Tools {
            exr_helper: tools.helper,
            oiio: tools.oiio,
            image_magick: tools.magick,
            decoder: tools.decoder,
            inspector: tools.inspector,
        },
        Some(color),
        None,
        1,
        256 * 1024 * 1024,
        remaining(deadline)?,
        cancel,
    )
    .map_err(io::Error::other)?;
    if prepared.header.color != color {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Embedded EXR color metadata conflicts with the requested preview interpretation",
        ));
    }
    if u64::from(prepared.header.width) * u64::from(prepared.header.height) > 16 * 1024 * 1024 {
        return Err(io::Error::other("EXR preview exceeds 16 megapixels"));
    }
    let output = prepared.scratch_directory.join("candidate.jxl");
    let mut args: Vec<std::ffi::OsString> =
        encoder_arguments(&prepared.intermediate, &output, settings, 1, false)
            .into_iter()
            .map(Into::into)
            .collect();
    args.extend(
        prepared
            .encoder_arguments
            .iter()
            .map(std::ffi::OsString::from),
    );
    run_tool(tools.encoder, &args, cancel, remaining(deadline)?).map_err(io::Error::other)?;
    let output_snapshot = SourceSnapshot::capture(&output, cancel)?;
    exr_output::verify(
        source,
        &output,
        &prepared,
        exr_output::Tools {
            decoder: tools.decoder,
            inspector: tools.inspector,
            exr_helper: tools.helper,
        },
        None,
        false,
        false,
        256 * 1024 * 1024,
        remaining(deadline)?,
        cancel,
    )?;
    let display = run_tool_binary(
        tools.decoder,
        &[
            output.as_os_str().into(),
            "-".into(),
            "--output_format=png".into(),
            "--display_nits=203".into(),
            "--color_space=RGB_D65_SRG_Rel_SRG".into(),
            "--bits_per_sample=8".into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining(deadline)?,
        16 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    let (png, width, height) = resize_display_png(&display)?;
    output_snapshot.assert_unchanged(cancel)?;
    prepared.assert_unchanged(cancel)?;
    source_snapshot.assert_unchanged(cancel)?;
    Ok(Preview {
        candidate,
        png,
        width,
        height,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn bounded_display_rejects_untagged_and_preserves_alpha() {
        let make = |tagged: bool| {
            let mut bytes = Vec::new();
            {
                let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                if tagged {
                    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
                }
                let mut writer = encoder.write_header().unwrap();
                writer.write_image_data(&[10, 20, 30, 40]).unwrap();
            }
            bytes
        };
        assert!(resize_display_png(&make(false)).is_err());
        let (bytes, w, h) = resize_display_png(&make(true)).unwrap();
        assert_eq!((w, h), (1, 1));
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(pixels, [10, 20, 30, 40]);
    }
    #[test]
    fn renders_verified_linear_and_aces_previews_and_preserves_source() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (helper, oiio, magick, encoder, decoder, inspector) = (
            bin.join("exr-alpha.exe"),
            bin.join("oiiotool.exe"),
            bin.join("imagemagick/magick.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if ![&helper, &oiio, &magick, &encoder, &decoder, &inspector]
            .iter()
            .all(|p| p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-exr-preview-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
        let cancel = AtomicBool::new(false);
        run_tool(
            &oiio,
            &[
                "--create".into(),
                "2x2".into(),
                "3".into(),
                "--fill:color=0.125,0.5,2.0".into(),
                "2x2".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        let settings: EncoderSettings = serde_json::from_value(
            serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap(),
        )
        .unwrap();
        for candidate in [Candidate::LinearSrgb, Candidate::AcesCg] {
            let preview = render(
                &source,
                &root,
                Tools {
                    helper: &helper,
                    oiio: &oiio,
                    magick: &magick,
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector,
                },
                candidate,
                &settings,
                &cancel,
                Duration::from_secs(60),
            )
            .unwrap();
            assert_eq!(preview.candidate, candidate);
            assert_eq!((preview.width, preview.height), (2, 2));
            assert!(preview.png.starts_with(b"\x89PNG\r\n\x1a\n"));
            assert_eq!(fs::read(&source).unwrap(), before);
        }
        assert_eq!(
            render(
                &source,
                &root,
                Tools {
                    helper: &helper,
                    oiio: &oiio,
                    magick: &magick,
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector
                },
                Candidate::Srgb,
                &settings,
                &cancel,
                Duration::from_secs(30)
            )
            .err()
            .unwrap()
            .kind(),
            io::ErrorKind::Unsupported
        );
        let rgba = root.join("rgba.exr");
        run_tool(
            &oiio,
            &[
                "--create".into(),
                "2x2".into(),
                "4".into(),
                "--fill:color=0.125,0.5,2.0,0.5".into(),
                "2x2".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                rgba.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let rgba_before = fs::read(&rgba).unwrap();
        for candidate in [Candidate::LinearSrgb, Candidate::AcesCg] {
            let preview = render(
                &rgba,
                &root,
                Tools {
                    helper: &helper,
                    oiio: &oiio,
                    magick: &magick,
                    encoder: &encoder,
                    decoder: &decoder,
                    inspector: &inspector,
                },
                candidate,
                &settings,
                &cancel,
                Duration::from_secs(60),
            )
            .unwrap();
            assert_eq!((preview.width, preview.height), (2, 2));
            assert!(preview.png.len() <= 256 * 1024);
            assert_eq!(fs::read(&rgba).unwrap(), rgba_before);
        }
        let large = root.join("large.exr");
        run_tool(
            &oiio,
            &[
                "--create".into(),
                "4097x4097".into(),
                "3".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                large.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(60),
        )
        .unwrap();
        let before_entries = fs::read_dir(&root).unwrap().count();
        let error = render(
            &large,
            &root,
            Tools {
                helper: &helper,
                oiio: &oiio,
                magick: &magick,
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            Candidate::LinearSrgb,
            &settings,
            &cancel,
            Duration::from_secs(60),
        )
        .err()
        .unwrap();
        assert!(error.to_string().contains("16 megapixels"));
        assert_eq!(fs::read_dir(&root).unwrap().count(), before_entries);
        fs::remove_dir_all(root).unwrap();
    }
}
