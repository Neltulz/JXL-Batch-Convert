//! Private IFF color previews. Not an IPC command or original-file action.
//! Scratch directory ancestors are locked; individual intermediate-file
//! replacement races and live resource limits remain unverified.
use crate::{
    encoder_arguments::{encoder_arguments, EncoderSettings},
    iff_decode, iff_inspection, iff_output, png_metadata,
    process_runner::{run_tool, run_tool_binary},
    source_identity::SourceSnapshot,
};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
pub struct Tools<'a> {
    pub oiio: &'a Path,
    pub encoder: &'a Path,
    pub decoder: &'a Path,
    pub inspector: &'a Path,
    pub magick: &'a Path,
}
pub struct Preview {
    pub interpretation: iff_inspection::IffColor,
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub scaled_from: Option<(u32, u32)>,
}
fn bad(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "IFF preview deadline expired"))
}
fn scaled_dimensions(width: u32, height: u32) -> (u32, u32) {
    let max = u64::from(width.max(height));
    (
        ((u64::from(width) * 1024 + max / 2) / max).max(1) as u32,
        ((u64::from(height) * 1024 + max / 2) / max).max(1) as u32,
    )
}
fn scale(
    source: &Path,
    scratch: &Path,
    tool: &Path,
    info: iff_decode::IffInfo,
    color: iff_decode::IffColor,
    cancel: &AtomicBool,
    deadline: Instant,
) -> io::Result<(
    PathBuf,
    PathBuf,
    SourceSnapshot,
    crate::output_commit::journal_io::LockedDirectory,
)> {
    let _root_guard = crate::output_commit::journal_io::LockedDirectory::open(scratch)?;
    let dir = scratch.join(format!("jxl-iff-scale-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir)?;
    let directory_guard = crate::output_commit::journal_io::LockedDirectory::open(&dir)?;
    let raw = dir.join("scaled.png");
    let (width, height) = scaled_dimensions(info.width, info.height);
    let args = vec![
        "--threads".into(),
        "1".into(),
        "--cache".into(),
        "128".into(),
        "--autotile".into(),
        "256".into(),
        "--noautocc".into(),
        "--no-autopremult".into(),
        source.as_os_str().to_owned(),
        "--attrib".into(),
        "oiio:ColorSpace".into(),
        if color == iff_decode::IffColor::Srgb {
            "sRGB".into()
        } else {
            "Linear".into()
        },
        "--attrib:type=int".into(),
        "oiio:UnassociatedAlpha".into(),
        "1".into(),
        "--resize".into(),
        format!("{width}x{height}").into(),
        "-d".into(),
        format!("uint{}", info.depth).into(),
        "-o".into(),
        raw.as_os_str().to_owned(),
    ];
    run_tool(tool, &args, cancel, remaining(deadline)?).map_err(io::Error::other)?;
    if fs::metadata(&raw)?.len() > 32 * 1024 * 1024 {
        return Err(bad("Scaled IFF PNG exceeds limit"));
    }
    let path = if color == iff_decode::IffColor::AcesCg {
        let tagged = dir.join("scaled-aces.png");
        iff_decode::tag_aces(&raw, &tagged)?;
        tagged
    } else {
        raw
    };
    let snapshot = SourceSnapshot::capture(&path, cancel)?;
    let mut header = [0u8; 33];
    fs::File::open(&path)?.read_exact(&mut header)?;
    if &header[..8] != b"\x89PNG\r\n\x1a\n"
        || &header[12..16] != b"IHDR"
        || u32::from_be_bytes(header[16..20].try_into().unwrap()) != width
        || u32::from_be_bytes(header[20..24].try_into().unwrap()) != height
        || header[24] != info.depth
        || header[25] != if info.channels == 4 { 6 } else { 2 }
        || png_metadata::inspect(&path, cancel)?.depth != info.depth
    {
        return Err(bad("Scaled IFF geometry, precision, or alpha changed"));
    }
    snapshot.assert_unchanged(cancel)?;
    Ok((path, dir, snapshot, directory_guard))
}
#[cfg(windows)]
pub fn render(
    source: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    settings: &EncoderSettings,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<Vec<Preview>> {
    if timeout.is_zero()
        || ![
            source,
            scratch,
            tools.oiio,
            tools.encoder,
            tools.decoder,
            tools.inspector,
            tools.magick,
        ]
        .iter()
        .all(|p| p.is_absolute())
    {
        return Err(bad("Invalid IFF preview request"));
    }
    let _scratch_guard = crate::output_commit::journal_io::LockedDirectory::open(scratch)?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| bad("Invalid IFF preview deadline"))?;
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    #[cfg(windows)]
    let source_pin = snapshot.pin_read_only(cancel)?;
    if snapshot.identity.size > 1024 * 1024 * 1024 {
        return Err(bad("IFF preview source exceeds 1 GiB"));
    }
    let info = iff_decode::inspect(source, tools.oiio, cancel, remaining(deadline)?)?;
    let pixels = u64::from(info.width) * u64::from(info.height);
    if pixels > 256 * 1024 * 1024 {
        return Err(bad("IFF preview exceeds 256 megapixels"));
    }
    let large = pixels > 16 * 1024 * 1024;
    let mut settings = settings.clone();
    settings.keep_invisible = true;
    settings.alpha_distance = 0.0;
    let mut previews = Vec::new();
    for color in [
        iff_decode::IffColor::Srgb,
        iff_decode::IffColor::LinearSrgb,
        iff_decode::IffColor::AcesCg,
    ] {
        let prepared = if large {
            None
        } else {
            Some(iff_decode::decode(
                source,
                scratch,
                tools.oiio,
                color,
                1,
                cancel,
                remaining(deadline)?,
            )?)
        };
        let scaled = if large {
            Some(scale(
                source, scratch, tools.oiio, info, color, cancel, deadline,
            )?)
        } else {
            None
        };
        snapshot.assert_unchanged(cancel)?;
        let path = prepared
            .as_ref()
            .map(|p| p.path.as_path())
            .or_else(|| scaled.as_ref().map(|s| s.0.as_path()))
            .ok_or_else(|| bad("Missing IFF preview input"))?;
        // Pin the scaled input (the unscaled PreparedIff already pins its
        // intermediate) for the whole encoder read, not just before and after.
        #[cfg(windows)]
        let scaled_pin = match &scaled {
            Some((_, _, identity, _)) => Some(identity.pin_read_only(cancel)?),
            None => None,
        };
        let directory = prepared
            .as_ref()
            .map(|p| p.scratch.as_path())
            .or_else(|| scaled.as_ref().map(|s| s.1.as_path()))
            .ok_or_else(|| bad("Missing IFF preview directory"))?;
        #[cfg(windows)]
        let candidate = crate::output_transaction::StagedOutput::create(
            directory,
            &directory.join("preview-journal"),
        )?;
        #[cfg(windows)]
        let mut args = encoder_arguments(path, Path::new("-"), &settings, 1, false)
            .into_iter()
            .map(Into::into)
            .collect::<Vec<std::ffi::OsString>>();
        let interpretation: iff_inspection::IffColor = color.into();
        args.extend([
            "-x".into(),
            format!("color_space={}", interpretation.encoding()).into(),
        ]);
        #[cfg(windows)]
        crate::stage_process::run_to_stage(
            tools.encoder,
            &args,
            &candidate,
            64 * 1024 * 1024,
            cancel,
            remaining(deadline)?,
        )
        .map_err(io::Error::other)?;
        #[cfg(windows)]
        let verified = candidate.capture_after_encoding(cancel)?;
        #[cfg(windows)]
        let encoded = candidate.path();
        #[cfg(windows)]
        let encoded_snapshot = SourceSnapshot::capture(encoded, cancel)?;
        #[cfg(windows)]
        if &encoded_snapshot.identity != verified.identity() {
            return Err(bad("IFF preview candidate identity changed"));
        }
        #[cfg(windows)]
        let encoded_pin = encoded_snapshot.pin_read_only(cancel)?;
        iff_output::inspect_jxl(
            encoded,
            tools.inspector,
            interpretation,
            cancel,
            remaining(deadline)?,
        )?;
        let display = run_tool_binary(
            tools.decoder,
            &[
                encoded.as_os_str().to_owned(),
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
        let (png, width, height) =
            crate::exr_previews::resize_display_png_to(&display, 1024, 8 * 1024 * 1024)?;
        encoded_snapshot.assert_unchanged(cancel)?;
        #[cfg(windows)]
        {
            encoded_pin.assert_unchanged(cancel)?;
            if let Some(pin) = &scaled_pin {
                pin.assert_unchanged(cancel)?;
            }
        }
        if let Some(prepared) = &prepared {
            prepared.assert_unchanged(cancel)?;
        }
        if let Some((_, _, identity, _)) = &scaled {
            identity.assert_unchanged(cancel)?;
        }
        snapshot.assert_unchanged(cancel)?;
        // Only the app-created candidate is eligible for identity-bound cleanup.
        // Decoder-created PNGs and their directories remain retained for review.
        let candidate_identity = encoded_snapshot.identity.clone();
        drop(encoded_pin);
        drop(encoded_snapshot);
        drop(verified);
        crate::iff_preview_cleanup::candidate(&candidate, &candidate_identity)?;
        previews.push(Preview {
            interpretation,
            png,
            width,
            height,
            scaled_from: large.then_some((info.width, info.height)),
        });
    }
    snapshot.assert_unchanged(cancel)?;
    #[cfg(windows)]
    source_pin.assert_unchanged(cancel)?;
    Ok(previews)
}

#[cfg(not(windows))]
pub fn render(
    _: &Path,
    _: &Path,
    _: Tools<'_>,
    _: &EncoderSettings,
    _: &AtomicBool,
    _: Duration,
) -> io::Result<Vec<Preview>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Secure IFF preview staging requires Windows",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn pinned_preview_intermediate_rejects_write_and_replacement() {
        let root = std::env::temp_dir().join(format!("jxl-iff-pin-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let file = root.join("candidate.jxl");
        fs::write(&file, b"candidate").unwrap();
        let cancel = AtomicBool::new(false);
        let snapshot = SourceSnapshot::capture(&file, &cancel).unwrap();
        let pin = snapshot.pin_read_only(&cancel).unwrap();
        assert!(fs::write(&file, b"replacement").is_err());
        assert!(fs::rename(&file, root.join("moved.jxl")).is_err());
        pin.assert_unchanged(&cancel).unwrap();
        drop(pin);
        assert_eq!(fs::read(&file).unwrap(), b"candidate");
        fs::remove_file(file).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn scales_large_real_iff_with_aspect_ratio_and_alpha() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (oiio, encoder, decoder, inspector, magick) = (
            bin.join("oiiotool.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
            bin.join("imagemagick/magick.exe"),
        );
        if ![&oiio, &encoder, &decoder, &inspector, &magick]
            .iter()
            .all(|p| p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-iff-large-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.iff");
        let cancel = AtomicBool::new(false);
        run_tool(
            &oiio,
            &[
                "--create".into(),
                "5000x3400".into(),
                "4".into(),
                "--fill:color=0.1,0.3,0.7,0.5".into(),
                "5000x3400+0+0".into(),
                "-d".into(),
                "uint8".into(),
                "-o".into(),
                source.as_os_str().to_owned(),
            ],
            &cancel,
            Duration::from_secs(90),
        )
        .unwrap();
        let source_snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let settings: EncoderSettings = serde_json::from_value(
            serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap(),
        )
        .unwrap();
        let previews = render(
            &source,
            &root,
            Tools {
                oiio: &oiio,
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
                magick: &magick,
            },
            &settings,
            &cancel,
            Duration::from_secs(180),
        )
        .unwrap();
        assert_eq!(previews.len(), 3);
        for (index, preview) in previews.into_iter().enumerate() {
            assert_eq!((preview.width, preview.height), (1024, 696));
            assert_eq!(preview.scaled_from, Some((5000, 3400)));
            assert_eq!(preview.png[25], 6);
            let saved = root.join(format!("preview-{index}.png"));
            fs::write(&saved, &preview.png).unwrap();
            let report = run_tool(
                &magick,
                &[
                    saved.as_os_str().to_owned(),
                    "-format".into(),
                    "%[fx:mean.a]".into(),
                    "info:".into(),
                ],
                &cancel,
                Duration::from_secs(30),
            )
            .unwrap();
            let alpha: f64 = report.stdout.trim().parse().unwrap();
            assert!((alpha - 0.5).abs() < 0.03, "alpha {alpha}");
        }
        source_snapshot.assert_unchanged(&cancel).unwrap();
        drop(source_snapshot);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_iff_previews_cover_all_three_choices_and_preserve_source() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (oiio, encoder, decoder, inspector, magick) = (
            bin.join("oiiotool.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
            bin.join("imagemagick/magick.exe"),
        );
        if ![&oiio, &encoder, &decoder, &inspector, &magick]
            .iter()
            .all(|p| p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-iff-previews-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.iff");
        let cancel = AtomicBool::new(false);
        run_tool(
            &oiio,
            &[
                "--create".into(),
                "2x2".into(),
                "4".into(),
                "--fill:color=0.1,0.3,0.7,0.5".into(),
                "2x2+0+0".into(),
                "-d".into(),
                "uint16".into(),
                "-o".into(),
                source.as_os_str().to_owned(),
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
        let previews = render(
            &source,
            &root,
            Tools {
                oiio: &oiio,
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
                magick: &magick,
            },
            &settings,
            &cancel,
            Duration::from_secs(120),
        )
        .unwrap();
        assert_eq!(previews.len(), 3);
        assert_ne!(previews[0].png, previews[1].png);
        assert_ne!(previews[1].png, previews[2].png);
        for preview in previews {
            assert_eq!((preview.width, preview.height), (2, 2));
            assert!(preview.png.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
        assert_eq!(fs::read(&source).unwrap(), before);
        for child in fs::read_dir(&root).unwrap() {
            let child = child.unwrap().path();
            if !child.is_dir() {
                continue;
            }
            for item in fs::read_dir(&child).unwrap() {
                let path = item.unwrap().path();
                assert_ne!(path.file_name().unwrap(), "display.png");
                assert_ne!(path.extension().and_then(|v| v.to_str()), Some("jxl"));
                if path.file_name().unwrap() == "preview-journal" {
                    assert_eq!(fs::read_dir(path).unwrap().count(), 0);
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }
}
