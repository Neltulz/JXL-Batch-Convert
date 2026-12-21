//! Identity-bound protection evidence. A general assessment is read-only.
//! Automatic pixel actions additionally require an exact published-output check.
#[cfg(test)]
mod fixtures;
mod raster;
use crate::{
    original_protection::{
        self, AncillaryMetadata, OutputBitDepth, ProtectionSettings, SourceContent,
    },
    output_commit::CommitReceipt,
    source_identity::{same_verified_output, ReadPin, SourceIdentity, SourceSnapshot},
};
pub(crate) use raster::PendingRaster;
use std::{
    fs::File,
    io,
    io::Read,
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

// PNG conversion also accepts text and physical dimensions. Never treat these
// as absent merely because the decoder returned pixels. Verify every CRC,
// including ancillary chunks, and bind the exact comparison bytes to the pin.
fn plain_png(source: &SourceSnapshot) -> io::Result<(Vec<u8>, Option<&'static str>)> {
    use sha2::{Digest, Sha256};
    let mut data = Vec::new();
    File::open(source.path())?
        .take(MAX_PNG_BYTES + 1)
        .read_to_end(&mut data)?;
    let invalid = || io::Error::other("PNG requires protection review");
    if data.len() as u64 > MAX_PNG_BYTES
        || format!("{:x}", Sha256::digest(&data)) != source.identity.sha256
    {
        return Err(invalid());
    }
    let mut rest = data
        .strip_prefix(b"\x89PNG\r\n\x1a\n")
        .ok_or_else(invalid)?;
    let mut intent = None;
    while !rest.is_empty() {
        let len =
            u32::from_be_bytes(rest.get(..4).ok_or_else(invalid)?.try_into().unwrap()) as usize;
        let end = len.checked_add(12).ok_or_else(invalid)?;
        let chunk = rest.get(..end).ok_or_else(invalid)?;
        let mut crc = flate2::Crc::new();
        crc.update(&chunk[4..end - 4]);
        if crc.sum().to_be_bytes() != chunk[end - 4..] {
            return Err(invalid());
        }
        match &chunk[4..8] {
            b"IHDR" | b"IDAT" | b"PLTE" | b"tRNS" => (),
            b"IEND" if end == rest.len() => (),
            b"sRGB" if len == 1 && intent.is_none() => {
                intent = Some(
                    *["Perceptual", "Relative", "Saturation", "Absolute"]
                        .get(chunk[8] as usize)
                        .ok_or_else(invalid)?,
                );
            }
            _ => return Err(invalid()),
        }
        rest = &rest[end..];
    }
    Ok((data, intent))
}

struct PlainPng {
    bytes: Vec<u8>,
    intent: Option<&'static str>,
}

fn png_content(
    source: &SourceSnapshot,
    allow_assumed: bool,
    cancel: &AtomicBool,
) -> io::Result<(SourceContent, PlainPng)> {
    if source.identity.size > MAX_PNG_BYTES {
        return Err(io::Error::other("PNG inspection limit exceeded"));
    }
    // Validate chunk order, static layout, precision and palette constraints.
    let (dimensions, assumed) = crate::pixel_conversion::png_properties(
        source.path(),
        &source.identity,
        cancel,
        allow_assumed,
    )?;
    let (file, intent) = plain_png(source)?;
    let mut decoder = png::Decoder::new_with_limits(
        file.as_slice(),
        png::Limits {
            bytes: MAX_DECODED_BYTES,
        },
    );
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(io::Error::other)?;
    let info = reader.info();
    let (color, depth) = reader.output_color_type();
    let gray = matches!(
        color,
        png::ColorType::Grayscale | png::ColorType::GrayscaleAlpha
    );
    let alpha = matches!(color, png::ColorType::Rgba | png::ColorType::GrayscaleAlpha);
    if assumed != intent.is_none()
        || info.srgb.is_none() != assumed
        || !matches!(depth, png::BitDepth::Eight | png::BitDepth::Sixteen)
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
    Ok((
        SourceContent {
            width: dimensions.width as u32,
            height: dimensions.height as u32,
            depth: depth as u32,
            frames: 1,
            alpha: Some(alpha),
            alpha_opaque: (!alpha).then_some(true),
            orientation: 1,
            colorspace: if gray { "Gray" } else { "sRGB" }.into(),
            profiles: vec![],
            ancillary_metadata: AncillaryMetadata::None,
            source_srgb: (!assumed).then_some(true),
        },
        PlainPng {
            bytes: file,
            intent,
        },
    ))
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
    assess_content(receipt, false, cancel).map(|(assessment, _)| assessment)
}

fn assess_content(
    receipt: &CommitReceipt,
    allow_assumed: bool,
    cancel: &AtomicBool,
) -> io::Result<(Assessment, Option<PlainPng>)> {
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
    let mut png = None;
    let result = match extension.as_str() {
        "png" => png_content(&source, allow_assumed, cancel).map(|(content, data)| {
            png = Some(data);
            content
        }),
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
    // Keep uncertain formats protected, but let a temporary read conflict
    // reach the caller so it can reacquire both pins and repeat the proof.
    let content = match result {
        Err(error) if extension == "png" && crate::retry::sharing_conflict(&error) => {
            return Err(error)
        }
        other => other.ok(),
    };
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
    Ok((
        Assessment {
            reasons,
            content,
            source,
            output,
            _source_pin: source_pin,
            _output_pin: output_pin,
        },
        png,
    ))
}

/// Only these checked, in-memory receipts may reach automatic removal.
/// Recovery records and general publication receipts cannot construct this type.
pub(crate) struct AutomaticReceipt {
    commit: CommitReceipt,
    kind: VerifiedKind,
}
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub(crate) enum VerifiedKind {
    Jpeg,
    Png { allow_assumed: bool },
    Raster { allow_assumed: bool },
}
impl From<crate::jpeg_batch::JpegReceipt> for AutomaticReceipt {
    fn from(value: crate::jpeg_batch::JpegReceipt) -> Self {
        Self {
            commit: value.into_commit(),
            kind: VerifiedKind::Jpeg,
        }
    }
}
impl AutomaticReceipt {
    pub(crate) fn verification(&self) -> VerifiedKind {
        self.kind
    }

    #[cfg(windows)]
    pub(crate) fn for_retry(
        commit: CommitReceipt,
        proof: &crate::original_retry_store::Authenticated,
        decoder: &std::path::Path,
        cancel: &AtomicBool,
    ) -> io::Result<Self> {
        let kind = proof.verification()
            .ok_or_else(|| io::Error::other("Missing preservation verification"))?;
        let receipt = Self { commit, kind };
        receipt.recheck_preservation(decoder, cancel)?;
        Ok(receipt)
    }

    #[cfg(windows)]
    pub(crate) fn recheck_preservation(
        &self,
        decoder: &std::path::Path,
        cancel: &AtomicBool,
    ) -> io::Result<()> {
        let commit = self.commit();
        let inspector = decoder.with_file_name("jxlinfo.exe");
        match self.kind {
            VerifiedKind::Png { allow_assumed } => {
                verify_png(commit, decoder, &inspector, allow_assumed, cancel)
            }
            VerifiedKind::Raster { allow_assumed } => {
                raster::verify(commit, decoder, &inspector, allow_assumed, cancel)
            }
            VerifiedKind::Jpeg => {
                if !crate::image_signature::jpeg_name(commit.source_path()) {
                    return Err(io::Error::other("JPEG source name requires protection review"));
                }
                let (pins, _) = assess_content(commit, false, cancel)?;
                if !crate::jpeg_reconstruction::verify(
                    &commit.destination,
                    decoder,
                    commit.source_identity(),
                    cancel,
                    std::time::Duration::from_secs(60),
                )? {
                    return Err(io::Error::other("JPEG reconstruction is not byte-exact"));
                }
                pins.revalidate(cancel)
            }
        }
    }
    pub fn commit(&self) -> &CommitReceipt {
        &self.commit
    }
    pub fn into_commit(self) -> CommitReceipt {
        self.commit
    }
    pub fn is_png(&self) -> bool {
        matches!(self.kind, VerifiedKind::Png { .. })
    }

    pub fn is_raster(&self) -> bool {
        matches!(self.kind, VerifiedKind::Raster { .. })
    }

    pub fn png(
        commit: CommitReceipt,
        decoder: &std::path::Path,
        inspector: &std::path::Path,
        allow_assumed: bool,
        cancel: &AtomicBool,
    ) -> Result<Self, CommitReceipt> {
        if crate::retry::retry_evidence(cancel, || {
            verify_png(&commit, decoder, inspector, allow_assumed, cancel)
        })
        .is_ok()
        {
            Ok(Self {
                commit,
                kind: VerifiedKind::Png { allow_assumed },
            })
        } else {
            Err(commit)
        }
    }
}

// Recheck the actual published winner under both pins. Settings alone cannot
// establish whether a comparison candidate or a near-lossless encode was exact.
fn verify_png(
    receipt: &CommitReceipt,
    decoder: &std::path::Path,
    inspector: &std::path::Path,
    allow_assumed: bool,
    cancel: &AtomicBool,
) -> io::Result<()> {
    use crate::{process_runner, verification};
    use std::time::Duration;
    let uncertain = || io::Error::other("PNG preservation not proven");
    if !receipt
        .source_path()
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("png"))
    {
        return Err(uncertain());
    }
    let (evidence, png) = assess_content(receipt, allow_assumed, cancel)?;
    let content = evidence.content.as_ref().ok_or_else(uncertain)?;
    let PlainPng {
        bytes: source,
        intent,
    } = png.ok_or_else(uncertain)?;
    let timeout = Duration::from_secs(60);
    let path = receipt.destination.as_os_str();
    let report = process_runner::run_tool(inspector, &["-v".into(), path.into()], cancel, timeout)
        .map_err(io::Error::other)?;
    let report = format!("{}\n{}", report.stdout, report.stderr);
    let output = verification::inspect_jxl_source(&report).map_err(io::Error::other)?;
    if u32::from(output.depth) != content.depth
        || Some(output.has_alpha) != content.alpha
        || output.colorspace
            != if content.colorspace == "Gray" {
                "sRGB-gray"
            } else {
                "sRGB"
            }
        || !verification::jxl_can_use_reference_png(&report)
        || output.width != content.width
        || output.height != content.height
        || intent.is_some_and(|expected| {
            verification::unique_field(&report, "Rendering intent") != Some(expected)
        })
        || !original_protection::protection_reasons_with_color_policy(
            receipt.source_path(),
            Some(content),
            &ProtectionSettings {
                output_bit_depth: OutputBitDepth::Bits(output.depth.into()),
                // These invariants are checked below against every decoded sample.
                keep_invisible: Some(true),
                alpha_distance: Some(0.0),
            },
            allow_assumed,
        )
        .is_empty()
    {
        return Err(uncertain());
    }
    let decoded = process_runner::run_png_verification_binary(
        decoder,
        &[
            path.into(),
            "-".into(),
            "--output_format=png".into(),
            format!("--bits_per_sample={}", output.depth).into(),
            "--num_threads=1".into(),
        ],
        cancel,
        timeout,
        MAX_PNG_BYTES as usize,
    )
    .map_err(io::Error::other)?;
    crate::png_samples::compare_encoded(
        &source,
        &decoded,
        crate::png_samples::Comparison {
            exact_color: true,
            exact_alpha: true,
            keep_invisible: true,
        },
        cancel,
    )?;
    evidence.revalidate(cancel)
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
    pub(super) fn root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("jxl-protection-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        root
    }

    pub(super) fn briefly_locked<T>(path: &Path, verify: impl FnOnce() -> T) -> T {
        use std::os::windows::fs::OpenOptionsExt;
        let lock = File::options().read(true).share_mode(0).open(path).unwrap();
        assert_eq!(File::open(path).unwrap_err().raw_os_error(), Some(32));
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(25));
                drop(lock);
            });
            verify()
        })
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
    fn png_metadata_and_corrupt_ancillary_crc_stay_protected() {
        let root = root();
        let source = root.join("source.png");
        let cancel = AtomicBool::new(false);
        let mut e = png::Encoder::new(File::create(&source).unwrap(), 2, 1);
        e.set_color(png::ColorType::Rgb);
        e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        e.add_text_chunk("Note".into(), "Keep me".into()).unwrap();
        e.write_header()
            .unwrap()
            .write_image_data(&[1, 2, 3, 4, 5, 6])
            .unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        assert!(png_content(&snapshot, false, &cancel).is_err());
        png(&source, true);
        let mut data = fs::read(&source).unwrap();
        let mut repeated_end = data.clone();
        repeated_end.extend_from_slice(&data[data.len() - 12..]);
        fs::write(&source, repeated_end).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        assert!(png_content(&snapshot, false, &cancel).is_err());
        let tag = data.windows(4).position(|w| w == b"sRGB").unwrap();
        data[tag + 5] ^= 1;
        fs::write(&source, data).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        assert!(png_content(&snapshot, false, &cancel).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn different_pixels_in_a_valid_jxl_do_not_authorize_removal() {
        let root = root();
        let source = root.join("source.png");
        png(&source, true);
        let other = root.join("different.png");
        let mut e = png::Encoder::new(File::create(&other).unwrap(), 2, 1);
        e.set_color(png::ColorType::Rgb);
        e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        e.write_header()
            .unwrap()
            .write_image_data(&[1, 2, 3, 4, 5, 7])
            .unwrap();
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let cancel = AtomicBool::new(false);
        let encoded = root.join("different.jxl");
        crate::process_runner::run_tool(
            &bin.join("cjxl.exe"),
            &[
                other.as_os_str().into(),
                encoded.as_os_str().into(),
                "-d".into(),
                "0".into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let stage = StagedOutput::create(&root, &root.join("journal")).unwrap();
        stage
            .write_bounded(&fs::read(encoded).unwrap(), 4096, &cancel)
            .unwrap();
        let verified = stage.capture_after_encoding(&cancel).unwrap();
        let snapshot = SourceSnapshot::capture(&source, &cancel).unwrap();
        let receipt = commit_png(
            ConvertedStage::fixture(stage, verified, source.clone(), snapshot),
            &source,
            &root.join("output.jxl"),
            &cancel,
        )
        .unwrap();
        let error = verify_png(
            &receipt,
            &bin.join("djxl.exe"),
            &bin.join("jxlinfo.exe"),
            false,
            &cancel,
        )
        .unwrap_err();
        assert!(error.to_string().contains("samples differ"), "{error}");
        // Access returning cannot turn mismatched samples into authorization.
        let protected = briefly_locked(&source, || {
            AutomaticReceipt::png(
                receipt,
                &bin.join("djxl.exe"),
                &bin.join("jxlinfo.exe"),
                false,
                &cancel,
            )
        });
        assert!(protected.is_err());
        assert!(source.exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn png_recycle_requires_exact_output_and_rechecks_both_identities() {
        use crate::{
            original_eligibility::assess_automatic_recycle,
            pixel_conversion::{convert_png, Tools},
        };
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let cancel = AtomicBool::new(false);
        for change_source in [false, true] {
            let root = root();
            let source = root.join("source.png");
            png(&source, true);
            let original = fs::read(&source).unwrap();
            let output = root.join("output.jxl");
            let stage = convert_png(
                &source,
                &root,
                &root.join("journal"),
                Tools {
                    encoder: &bin.join("cjxl.exe"),
                    decoder: &decoder,
                    inspector: &inspector,
                },
                &cancel,
                Duration::from_secs(30),
            )
            .unwrap();
            let commit = commit_png(stage, &source, &output, &cancel).unwrap();
            let verified = briefly_locked(if change_source { &source } else { &output }, || {
                AutomaticReceipt::png(commit, &decoder, &inspector, false, &cancel)
            })
            .unwrap();
            let eligibility = assess_automatic_recycle(&verified, false, &cancel)
                .unwrap()
                .unwrap();
            assert_eq!(eligibility.action(), crate::original_move::Action::Recycle);
            drop(eligibility);
            fs::write(
                if change_source { &source } else { &output },
                b"replacement",
            )
            .unwrap();
            assert!(assess_automatic_recycle(&verified, false, &cancel).is_err());
            if !change_source {
                assert_eq!(fs::read(&source).unwrap(), original);
            }
            fs::remove_dir_all(root).unwrap();
        }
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
