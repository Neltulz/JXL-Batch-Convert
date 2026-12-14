//! Identity-bound, read-only protection evidence. It never grants an action.
//! Output precision, color and alpha preservation remain unknown until
//! independently verified output semantics are bound to the same receipt.
use crate::{
    original_protection::{
        self, AncillaryMetadata, OutputBitDepth, ProtectionSettings, SourceContent,
    },
    output_commit::CommitReceipt,
    source_identity::{same_verified_output, ReadPin, SourceIdentity, SourceSnapshot},
};
use std::{
    fs::File,
    io,
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_PNG_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DECODED_BYTES: usize = 64 * 1024 * 1024;

pub struct Assessment {
    pub reasons: Vec<String>,
    pub content: Option<SourceContent>,
    source: SourceSnapshot,
    output: SourceSnapshot,
    _source_pin: ReadPin,
    _output_pin: ReadPin,
}
impl Assessment {
    pub fn source_identity(&self) -> &SourceIdentity {
        &self.source.identity
    }
    pub fn output_identity(&self) -> &SourceIdentity {
        &self.output.identity
    }
    pub fn revalidate(&self, cancel: &AtomicBool) -> io::Result<()> {
        self.source.assert_unchanged(cancel)?;
        self.output.assert_unchanged(cancel)
    }
}

fn png_content(source: &SourceSnapshot, cancel: &AtomicBool) -> io::Result<SourceContent> {
    if source.identity.size > MAX_PNG_BYTES {
        return Err(io::Error::other("PNG inspection limit exceeded"));
    }
    // This strict inspector accepts only static, explicit-sRGB 8-bit RGB PNGs
    // without auxiliary chunks. The decoder additionally checks PNG integrity.
    let dimensions =
        crate::pixel_conversion::png_dimensions(source.path(), &source.identity, cancel)?;
    let file = File::open(source.path())?;
    let decoder = png::Decoder::new_with_limits(
        file,
        png::Limits {
            bytes: MAX_DECODED_BYTES,
        },
    );
    let mut reader = decoder.read_info().map_err(io::Error::other)?;
    let info = reader.info();
    if info.color_type != png::ColorType::Rgb
        || info.bit_depth != png::BitDepth::Eight
        || info.srgb.is_none()
        || info.icc_profile.is_some()
        || u64::from(info.width) != dimensions.width
        || u64::from(info.height) != dimensions.height
    {
        return Err(io::Error::other("Unsupported PNG evidence"));
    }
    let length = reader.output_buffer_size();
    if length > MAX_DECODED_BYTES {
        return Err(io::Error::other("PNG decoded data exceeds limit"));
    }
    let mut pixels = vec![0; length];
    reader.next_frame(&mut pixels).map_err(io::Error::other)?;
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Inspection cancelled",
        ));
    }
    source.assert_unchanged(cancel)?;
    Ok(SourceContent {
        width: dimensions.width as u32,
        height: dimensions.height as u32,
        depth: 8,
        frames: 1,
        alpha: Some(false),
        alpha_opaque: Some(true),
        orientation: 1,
        colorspace: "sRGB".into(),
        profiles: vec![],
        ancillary_metadata: AncillaryMetadata::None,
        source_srgb: Some(true),
    })
}

fn jfif_content(source: &SourceSnapshot, cancel: &AtomicBool) -> io::Result<SourceContent> {
    let info = crate::jpeg_inspection::inspect(source.path())?;
    source.assert_unchanged(cancel)?;
    // JFIF does not prove primaries; its density and reconstruction data also
    // have not been shown to survive in the output.
    Ok(SourceContent {
        width: info.width.into(),
        height: info.height.into(),
        depth: 8,
        frames: 1,
        alpha: Some(false),
        alpha_opaque: Some(true),
        orientation: info.orientation,
        colorspace: info.color.into(),
        profiles: vec![],
        ancillary_metadata: AncillaryMetadata::Unknown,
        source_srgb: None,
    })
}

pub fn inspect(receipt: &CommitReceipt, cancel: &AtomicBool) -> io::Result<Assessment> {
    let source = SourceSnapshot::capture(receipt.source_path(), cancel)?;
    if &source.identity != receipt.source_identity() {
        return Err(io::Error::other("Source changed since conversion"));
    }
    let source_pin = source.pin_read_only(cancel)?;
    let output = SourceSnapshot::capture(&receipt.destination, cancel)?;
    if !same_verified_output(&output.identity, receipt.output_identity()) {
        return Err(io::Error::other("Output changed since conversion"));
    }
    let output_pin = output.pin_read_only(cancel)?;
    let extension = source
        .path()
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let result = match extension.as_str() {
        "png" => png_content(&source, cancel),
        "jpg" | "jpeg" | "jpe" | "jfif" => jfif_content(&source, cancel),
        _ => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Source requires protection review",
        )),
    };
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Inspection cancelled",
        ));
    }
    let content = result.ok();
    source.assert_unchanged(cancel)?;
    output.assert_unchanged(cancel)?;
    let reasons = original_protection::protection_reasons(
        source.path(),
        content.as_ref(),
        &ProtectionSettings {
            output_bit_depth: OutputBitDepth::Unknown,
            keep_invisible: None,
            alpha_distance: None,
        },
    );
    Ok(Assessment {
        reasons,
        content,
        source,
        output,
        _source_pin: source_pin,
        _output_pin: output_pin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        output_commit::commit_png, output_transaction::StagedOutput,
        pixel_conversion::ConvertedStage,
    };
    use std::{
        fs,
        path::{Path, PathBuf},
        time::Duration,
    };
    fn receipt(root: &Path, source: &Path) -> CommitReceipt {
        let cancel = AtomicBool::new(false);
        let stage = StagedOutput::create(root, &root.join("journal")).unwrap();
        stage.write_bounded(b"output", 32, &cancel).unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(source, &cancel).unwrap();
        commit_png(
            ConvertedStage::fixture(stage, verified, source.to_owned(), snapshot),
            source,
            &root.join("output.jxl"),
            &cancel,
        )
        .unwrap()
    }
    fn root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("jxl-protection-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        root
    }
    fn png(path: &Path, tagged: bool) {
        let mut encoder = png::Encoder::new(File::create(path).unwrap(), 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        if tagged {
            encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        }
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[1, 2, 3, 4, 5, 6])
            .unwrap();
    }
    #[test]
    fn valid_png_is_identity_bound_but_output_uncertainty_stays_protected() {
        let root = root();
        let source = root.join("source.png");
        png(&source, true);
        let receipt = receipt(&root, &source);
        let assessed = inspect(&receipt, &AtomicBool::new(false)).unwrap();
        assert_eq!(assessed.content.as_ref().unwrap().source_srgb, Some(true));
        assert!(assessed
            .reasons
            .iter()
            .any(|r| r.contains("Output precision setting is unknown")));
        assert!(fs::write(&source, b"replacement").is_err());
        assert!(fs::write(&receipt.destination, b"replacement").is_err());
        assessed.revalidate(&AtomicBool::new(false)).unwrap();
        drop(assessed);
        fs::write(&source, b"changed").unwrap();
        assert!(inspect(&receipt, &AtomicBool::new(false)).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn untagged_and_complex_formats_remain_protected() {
        for ext in ["png", "psd"] {
            let root = root();
            let source = root.join(format!("source.{ext}"));
            if ext == "png" {
                png(&source, false);
            } else {
                fs::write(&source, b"complex").unwrap();
            }
            let receipt = receipt(&root, &source);
            let assessed = inspect(&receipt, &AtomicBool::new(false)).unwrap();
            assert!(assessed.content.is_none());
            assert!(!assessed.reasons.is_empty());
            drop(assessed);
            fs::write(&receipt.destination, b"changed").unwrap();
            assert!(inspect(&receipt, &AtomicBool::new(false)).is_err());
            fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    fn corrupt_png_is_not_treated_as_evidence() {
        let root = root();
        let source = root.join("source.png");
        png(&source, true);
        let mut bytes = fs::read(&source).unwrap();
        let at = bytes.windows(4).position(|v| v == b"IDAT").unwrap();
        let length = u32::from_be_bytes(bytes[at - 4..at].try_into().unwrap()) as usize;
        bytes[at + 4 + length] ^= 1;
        fs::write(&source, bytes).unwrap();
        let receipt = receipt(&root, &source);
        let assessed = inspect(&receipt, &AtomicBool::new(false)).unwrap();
        assert!(assessed.content.is_none());
        assert!(!assessed.reasons.is_empty());
        drop(assessed);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_jfif_never_invents_source_color_or_metadata_preservation() {
        let root = root();
        let source = root.join("source.jpg");
        let magick = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/imagemagick/magick.exe");
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "2x2".into(),
                "xc:red".into(),
                "-interlace".into(),
                "none".into(),
                "-strip".into(),
                source.as_os_str().to_owned(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(15),
        )
        .unwrap();
        let receipt = receipt(&root, &source);
        let assessed = inspect(&receipt, &AtomicBool::new(false)).unwrap();
        let content = assessed
            .content
            .as_ref()
            .expect("fixture must be narrow JFIF");
        assert_eq!(content.source_srgb, None);
        assert_eq!(content.ancillary_metadata, AncillaryMetadata::Unknown);
        assert!(!assessed.reasons.is_empty());
        drop(assessed);
        fs::remove_dir_all(root).unwrap();
    }
}
