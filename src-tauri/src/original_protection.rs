//! Conservative, read-only assessment of information that JXL may not retain.
//!
//! An empty list is not authorization to modify an original: callers must also
//! validate conversion, output, and source identities and apply the journaled
//! original-action policy. Missing or invalid evidence is treated as a risk.
use crate::input_validation;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AncillaryMetadata {
    None,
    Present,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct SourceContent {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub frames: u32,
    pub alpha: Option<bool>,
    /// True only after a complete pixel scan establishes opacity.
    pub alpha_opaque: Option<bool>,
    pub orientation: u8,
    pub colorspace: String,
    pub profiles: Vec<String>,
    pub ancillary_metadata: AncillaryMetadata,
    /// True only when independent source-color inspection proves sRGB.
    pub source_srgb: Option<bool>,
}

#[derive(Debug, Clone, Copy)]
pub enum OutputBitDepth {
    Auto,
    Bits(u32),
    Unknown,
}

#[derive(Debug, Clone, Copy)]
pub struct ProtectionSettings {
    pub output_bit_depth: OutputBitDepth,
    pub keep_invisible: Option<bool>,
    pub alpha_distance: Option<f64>,
}

/// Reasons are informational and must never be the sole authorization for a
/// source-file action. The source inspector must run independently and mark
/// any unproven result as unknown.
pub fn protection_reasons(
    path: &Path,
    content: Option<&SourceContent>,
    settings: &ProtectionSettings,
) -> Vec<String> {
    protection_reasons_with_color_policy(path, content, settings, false)
}

pub(crate) fn protection_reasons_with_color_policy(
    path: &Path,
    content: Option<&SourceContent>,
    settings: &ProtectionSettings,
    allow_untagged: bool,
) -> Vec<String> {
    let mut reasons = Vec::new();
    let extension = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let special = match extension.as_str() {
        "psd" | "psb" => Some("Photoshop layers and document data are not preserved."),
        "exr" => Some(
            "EXR attributes, parts, channels, and floating-point content need preservation review.",
        ),
        "iff" => Some("IFF metadata and color interpretation require preservation review."),
        "tif" | "tiff" => Some("TIFF pages, tags, and extra channels need preservation review."),
        "tga" | "icb" | "vda" | "vst" => Some("TGA extension and developer data may be omitted."),
        "ico" => Some("Only the largest icon image is converted."),
        "cur" => Some("Cursor images and hotspot data are not preserved."),
        "jxr" | "wdp" | "hdp" => {
            Some("JPEG XR attributes and reconstruction data need preservation review.")
        }
        _ => None,
    };
    if let Some(reason) = special {
        reasons.push(reason.into());
    }
    if !input_validation::is_supported(path) {
        reasons.push("Source format could not be identified.".into());
    }
    match content {
        None => reasons.push("Content inspection was inconclusive.".into()),
        Some(source) => {
            if source.width == 0
                || source.height == 0
                || source.depth == 0
                || source.frames == 0
                || !(1..=8).contains(&source.orientation)
                || source.alpha.is_none()
            {
                reasons.push("Source dimensions, precision, frames, orientation, or alpha inspection was inconclusive.".into());
            }
            match source.ancillary_metadata {
                AncillaryMetadata::None => (),
                AncillaryMetadata::Present => {
                    reasons.push("Source ancillary metadata may not be preserved.".into())
                }
                AncillaryMetadata::Unknown => {
                    reasons.push("Source ancillary metadata could not be ruled out.".into())
                }
            }
            if source.frames > 1 {
                reasons.push("The source contains multiple frames, pages, or layers.".into());
            }
            if !source.profiles.is_empty() {
                reasons.push(
                    "Embedded profiles or metadata have not been compared byte for byte.".into(),
                );
            }
            if !["srgb", "rgb", "gray", "lineargray"]
                .iter()
                .any(|v| source.colorspace.eq_ignore_ascii_case(v))
            {
                reasons.push(format!(
                    "Source color model {} may be transformed.",
                    if source.colorspace.is_empty() {
                        "unknown"
                    } else {
                        &source.colorspace
                    }
                ));
            }
            // The Electron conversion verifier independently requires proven
            // source color. Include it here as an additional protective signal.
            if source.source_srgb != Some(true) && !(allow_untagged && source.source_srgb.is_none()) {
                reasons.push(
                    "Source color interpretation could not be independently verified.".into(),
                );
            }
            if let OutputBitDepth::Bits(depth) = settings.output_bit_depth {
                if ![8, 10, 12, 16].contains(&depth) {
                    reasons.push("Output precision setting is invalid.".into());
                } else if depth < source.depth {
                    reasons.push(format!(
                        "Output precision is reduced from {} to {} bits.",
                        source.depth, depth
                    ));
                }
            }
        }
    }
    if matches!(settings.output_bit_depth, OutputBitDepth::Unknown) {
        reasons.push("Output precision setting is unknown.".into());
    }
    let may_have_alpha = !matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif")
        && content.is_none_or(|c| c.alpha != Some(false) && c.alpha_opaque != Some(true));
    if may_have_alpha {
        match settings.keep_invisible {
            Some(false) => {
                reasons.push("RGB values under fully transparent pixels may be discarded.".into())
            }
            None => reasons.push("Transparent-pixel preservation setting is unknown.".into()),
            Some(true) => (),
        }
        match settings.alpha_distance {
            Some(value) if value.is_finite() && (0.0..=25.0).contains(&value) => {
                if value > 0.0 {
                    reasons.push("Alpha is encoded with a lossy distance.".into());
                }
            }
            _ => reasons.push("Alpha encoding setting is unknown or invalid.".into()),
        }
    }
    reasons
}

#[cfg(test)]
mod tests {
    use super::*;
    fn safe_source() -> SourceContent {
        SourceContent {
            width: 1,
            height: 1,
            depth: 8,
            frames: 1,
            alpha: Some(false),
            alpha_opaque: None,
            orientation: 1,
            colorspace: "sRGB".into(),
            profiles: vec![],
            ancillary_metadata: AncillaryMetadata::None,
            source_srgb: Some(true),
        }
    }
    fn safe_settings() -> ProtectionSettings {
        ProtectionSettings {
            output_bit_depth: OutputBitDepth::Auto,
            keep_invisible: Some(true),
            alpha_distance: Some(0.0),
        }
    }
    fn reasons(
        path: &str,
        source: Option<&SourceContent>,
        settings: &ProtectionSettings,
    ) -> String {
        protection_reasons(Path::new(path), source, settings).join(" ")
    }
    #[test]
    fn special_formats_always_require_review_even_with_safe_metadata() {
        for extension in [
            "psd", "psb", "exr", "iff", "tif", "tiff", "tga", "icb", "vda", "vst", "ico", "cur",
            "jxr", "wdp", "hdp",
        ] {
            assert!(
                !reasons(
                    &format!("image.{extension}"),
                    Some(&safe_source()),
                    &safe_settings()
                )
                .is_empty(),
                "{extension}"
            );
        }
    }
    #[test]
    fn known_simple_source_is_not_flagged() {
        assert!(reasons("image.PNG", Some(&safe_source()), &safe_settings()).is_empty());
    }
    #[test]
    fn missing_evidence_fails_closed() {
        assert!(reasons("image.psd", None, &safe_settings()).contains("inconclusive"));
        let mut source = safe_source();
        source.ancillary_metadata = AncillaryMetadata::Unknown;
        source.source_srgb = None;
        source.alpha = None;
        let result = reasons("image.png", Some(&source), &safe_settings());
        assert!(
            result.contains("could not be ruled out")
                && result.contains("color interpretation")
                && result.contains("inconclusive")
        );
    }
    #[test]
    fn layered_metadata_precision_and_alpha_are_reported() {
        let mut source = safe_source();
        source.depth = 16;
        source.frames = 2;
        source.alpha = Some(true);
        source.colorspace = "CMYK".into();
        source.profiles.push("exif".into());
        source.ancillary_metadata = AncillaryMetadata::Present;
        let settings = ProtectionSettings {
            output_bit_depth: OutputBitDepth::Bits(8),
            keep_invisible: Some(false),
            alpha_distance: Some(1.0),
        };
        let result = reasons("image.tif", Some(&source), &settings);
        for word in [
            "metadata",
            "frames",
            "profiles",
            "CMYK",
            "precision",
            "transparent",
            "Alpha",
        ] {
            assert!(result.contains(word), "{word}: {result}");
        }
    }
    #[test]
    fn proven_opaque_or_jpeg_avoids_irrelevant_alpha_warning() {
        let mut source = safe_source();
        source.alpha = Some(true);
        source.alpha_opaque = Some(true);
        let settings = ProtectionSettings {
            output_bit_depth: OutputBitDepth::Auto,
            keep_invisible: Some(false),
            alpha_distance: Some(1.0),
        };
        assert!(!reasons("image.png", Some(&source), &settings).contains("transparent"));
        assert!(!reasons("image.jpg", None, &settings).contains("Alpha is encoded"));
    }
    #[test]
    fn invalid_settings_and_inspection_remain_protected() {
        let mut source = safe_source();
        source.width = 0;
        source.alpha = Some(true);
        let settings = ProtectionSettings {
            output_bit_depth: OutputBitDepth::Unknown,
            keep_invisible: None,
            alpha_distance: Some(f64::NAN),
        };
        let result = reasons("image.png", Some(&source), &settings);
        assert!(
            result.contains("inconclusive")
                && result.contains("precision setting is unknown")
                && result.contains("preservation setting is unknown")
                && result.contains("invalid")
        );
    }

    #[test]
    fn unsupported_format_is_never_treated_as_safe() {
        assert!(
            reasons("image.unrecognized", Some(&safe_source()), &safe_settings())
                .contains("Source format could not be identified")
        );
    }
}
