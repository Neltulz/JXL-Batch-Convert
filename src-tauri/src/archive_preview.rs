//! Private bounded medium preview for inclusion in a verified 7z archive.
//! Scratch is retained; an app-owned directory and pinned inputs limit races.
use crate::{
    output_commit::ArchiveEvidence,
    output_transaction::StagedOutput,
    source_identity::{same_verified_output, SourceSnapshot},
};
use std::{
    ffi::OsString,
    fs::OpenOptions,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
pub struct Tools<'a> {
    pub magick: &'a Path,
    pub encoder: &'a Path,
    pub decoder: &'a Path,
}
pub struct Preview {
    pub path: PathBuf,
    _scratch: crate::restricted_scratch::RestrictedScratch,
    _pin: crate::source_identity::ReadPin,
}
impl Preview {
    pub fn cleanup(self, protected: &[crate::source_identity::SourceIdentity]) -> io::Result<()> {
        let Self { _scratch, _pin, .. } = self;
        drop(_pin);
        _scratch.cleanup(protected)
    }
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "Archive preview timed out"))
}
fn png_dimensions(bytes: &[u8]) -> io::Result<(u32, u32)> {
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_limits(png::Limits {
        bytes: 16 * 1024 * 1024,
    });
    let mut r = d.read_info().map_err(io::Error::other)?;
    let info = r.info();
    if info.width == 0
        || info.height == 0
        || info.width > 1600
        || info.height > 1600
        || info.bit_depth != png::BitDepth::Eight
        || !matches!(info.color_type, png::ColorType::Rgb | png::ColorType::Rgba)
    {
        return Err(io::Error::other("Unsupported preview PNG"));
    }
    let dims = (info.width, info.height);
    let size = r.output_buffer_size();
    if size > 16 * 1024 * 1024 {
        return Err(io::Error::other("Preview exceeds memory limit"));
    }
    let mut pixels = vec![0; size];
    r.next_frame(&mut pixels).map_err(io::Error::other)?;
    Ok(dims)
}
pub fn generate(
    receipt: &ArchiveEvidence,
    scratch_root: &Path,
    journal: &Path,
    tools: Tools<'_>,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<Preview> {
    if ![
        scratch_root,
        journal,
        tools.magick,
        tools.encoder,
        tools.decoder,
    ]
    .iter()
    .all(|p| p.is_absolute())
        || timeout.is_zero()
        || timeout > Duration::from_secs(7200)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid archive preview request",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::other("Invalid deadline"))?;
    let output = SourceSnapshot::capture(receipt.destination(), cancel)?;
    if !same_verified_output(&output.identity, receipt.output_identity()) {
        return Err(io::Error::other("Converted output changed"));
    }
    let output_pin = output.pin_read_only(cancel)?;
    let mut scratch = crate::restricted_scratch::RestrictedScratch::create(scratch_root)?;
    let mut input = OsString::from("JXL:");
    input.push(receipt.destination().as_os_str());
    input.push("[0]");
    let args: Vec<OsString> = [
        "-limit", "thread", "1", "-limit", "memory", "128MiB", "-limit", "map", "256MiB", "-limit",
        "disk", "0",
    ]
    .into_iter()
    .map(Into::into)
    .chain(std::iter::once(input))
    .chain(
        [
            "-auto-orient",
            "-colorspace",
            "sRGB",
            "-resize",
            "1600x1600>",
            "-strip",
            "-define",
            "png:include-chunk=sRGB",
            "-depth",
            "8",
            "PNG32:-",
        ]
        .into_iter()
        .map(Into::into),
    )
    .collect();
    let (png, _) = crate::process_runner::run_tool_binary_limited(
        tools.magick,
        &args,
        cancel,
        remaining(deadline)?,
        16 * 1024 * 1024,
        512 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    let dimensions = png_dimensions(&png)?;
    output_pin.assert_unchanged(cancel)?;
    let png_path = scratch.path.join("preview-input.png");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&png_path)?;
    file.write_all(&png)?;
    file.sync_all()?;
    drop(file);
    let png_snapshot = SourceSnapshot::capture(&png_path, cancel)?;
    use sha2::Digest;
    if png_snapshot.identity.size != png.len() as u64
        || png_snapshot.identity.sha256 != format!("{:x}", sha2::Sha256::digest(&png))
    {
        return Err(io::Error::other("Preview input changed before pinning"));
    }
    let png_pin = png_snapshot.pin_read_only(cancel)?;
    scratch.register(&png_path, &png_snapshot.identity)?;
    let stage = StagedOutput::create(&scratch.path, journal)?;
    let args = [
        png_path.as_os_str().into(),
        "-".into(),
        "--distance=1".into(),
        "--effort=3".into(),
        "--num_threads=1".into(),
    ];
    crate::stage_process::run_to_stage_limited(
        tools.encoder,
        &args,
        &stage,
        16 * 1024 * 1024,
        cancel,
        remaining(deadline)?,
        512 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    let verified = stage.capture_after_encoding(cancel)?;
    let snapshot = SourceSnapshot::capture(stage.path(), cancel)?;
    let stage_pin = snapshot.pin_read_only(cancel)?;
    let args = [
        stage.path().as_os_str().into(),
        "-".into(),
        "--output_format=png".into(),
    ];
    let (decoded, _) = crate::process_runner::run_tool_binary_limited(
        tools.decoder,
        &args,
        cancel,
        remaining(deadline)?,
        16 * 1024 * 1024,
        512 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    if png_dimensions(&decoded)? != dimensions {
        return Err(io::Error::other("Preview dimensions changed"));
    }
    stage_pin.assert_unchanged(cancel)?;
    png_pin.assert_unchanged(cancel)?;
    output_pin.assert_unchanged(cancel)?;
    let identity = verified.identity().clone();
    drop(stage_pin);
    drop(snapshot);
    drop(verified);
    let name = if receipt
        .source_path()
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("preview.jxl"))
    {
        "image-preview.jxl"
    } else {
        "preview.jxl"
    };
    let path = scratch.path.join(name);
    crate::output_publish::publish_no_clobber(&stage, &identity, &path, cancel)?;
    let snapshot = SourceSnapshot::capture(&path, cancel)?;
    if !same_verified_output(&snapshot.identity, &identity) {
        return Err(io::Error::other("Published preview changed"));
    }
    let pin = snapshot.pin_read_only(cancel)?;
    scratch.register(&path, &snapshot.identity)?;
    scratch.seal()?;
    Ok(Preview {
        path,
        _scratch: scratch,
        _pin: pin,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn generates_decodable_medium_preview_from_verified_output_without_touching_source() {
        let root =
            std::env::temp_dir().join(format!("jxl-archive-medium-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let encoder = bin.join("cjxl.exe");
        let decoder = bin.join("djxl.exe");
        let magick = bin.join("imagemagick/magick.exe");
        assert!(encoder.is_file() && decoder.is_file() && magick.is_file());
        let source = root.join("source.png");
        {
            let mut e = png::Encoder::new(fs::File::create(&source).unwrap(), 2000, 10);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            e.write_header()
                .unwrap()
                .write_image_data(&vec![88u8; 2000 * 10 * 3])
                .unwrap();
        }
        let bytes = fs::read(&source).unwrap();
        let encoded = root.join("input.jxl");
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &encoder,
            &[
                source.as_os_str().into(),
                encoded.as_os_str().into(),
                "--num_threads=1".into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let journal = root.join("journal");
        let stage = StagedOutput::create(&root, &journal).unwrap();
        stage
            .write_bounded(&fs::read(&encoded).unwrap(), 16 * 1024 * 1024, &cancel)
            .unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = crate::output_commit::commit_png(
            crate::pixel_conversion::ConvertedStage::fixture(
                stage,
                verified,
                source.clone(),
                snapshot,
            ),
            &source,
            &root.join("output.jxl"),
            &cancel,
        )
        .unwrap();
        let preview = generate(
            &receipt.archive_evidence(),
            &root,
            &journal,
            Tools {
                magick: &magick,
                encoder: &encoder,
                decoder: &decoder,
            },
            &cancel,
            Duration::from_secs(60),
        )
        .unwrap();
        assert!(preview.path.exists());
        assert_eq!(fs::read(&source).unwrap(), bytes);
        let preview_path = preview.path.clone();
        assert!(fs::write(&preview_path, b"replacement").is_err());
        assert!(fs::rename(&preview_path, preview_path.with_extension("moved")).is_err());
        let output = crate::process_runner::run_tool_binary_limited(
            &decoder,
            &[
                preview_path.as_os_str().into(),
                "-".into(),
                "--output_format=png".into(),
            ],
            &cancel,
            Duration::from_secs(20),
            16 * 1024 * 1024,
            512 * 1024 * 1024,
        )
        .unwrap()
        .0;
        assert_eq!(png_dimensions(&output).unwrap(), (1600, 8));
        drop(preview);
        fs::remove_dir_all(root).unwrap();
    }
}
