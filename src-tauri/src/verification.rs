//! Pure inspection checks for a future independently decoded JXL output.
//!
//! This is not an authorization to move or delete an original. A complete
//! pipeline must separately run trusted decoder/inspector tools, verify the
//! committed output and source identity, and guard the subsequent operation.

#[derive(Debug, Clone)]
pub struct SourceInfo {
    pub width: u32,
    pub height: u32,
    pub orientation: u8,
    pub frames: u32,
    pub depth: u8,
    pub has_alpha: bool,
    pub alpha_proven_opaque: bool,
    pub colorspace: String,
    pub profiles: Vec<String>,
    pub source_srgb_proven: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Validation {
    pub verified: bool,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrTransfer {
    Pq,
    Hlg,
}

/// Check the declared output precision and, for HDR, its transfer and BT.2020
/// color metadata. Pixel values and source identity must be verified separately.
pub fn verify_high_depth(
    report: &str,
    depth: u8,
    transfer: Option<HdrTransfer>,
) -> Result<(), &'static str> {
    let inspection = Inspection::parse(report);
    if depth == 0 || inspection.depth != Some(depth) {
        return Err("Output bit depth was not preserved");
    }
    if let Some(transfer) = transfer {
        let expected = match transfer {
            HdrTransfer::Pq => "PQ",
            HdrTransfer::Hlg => "HLG",
        };
        if !unique_field(report, "Transfer function")
            .is_some_and(|v| v.eq_ignore_ascii_case(expected))
            || !unique_field(report, "Primaries")
                .is_some_and(|v| v.eq_ignore_ascii_case("Rec.2100"))
            || !unique_field(report, "White point").is_some_and(|v| v.eq_ignore_ascii_case("D65"))
        {
            return Err("Output HDR color metadata was not preserved");
        }
    }
    Ok(())
}

/// A verified opaque channel may be omitted. Present alpha keeps its sample precision.
pub(crate) fn verify_alpha_depth(report: &str, depth: u8) -> Result<(), &'static str> {
    if Inspection::parse(report).has_alpha
        && unique_field(report, "bits per sample").and_then(|value| value.parse().ok()) != Some(depth)
    {
        return Err("Output alpha precision does not match the source");
    }
    Ok(())
}

/// Inspected text and decode success must come from trusted, independent tools.
/// No filesystem operation is performed here.
pub fn verify_original_eligibility(
    source: Option<&SourceInfo>,
    output_depth: Option<u8>,
    decoder_succeeded: bool,
    inspection: Option<&str>,
) -> Validation {
    verify_original_eligibility_inner(source, output_depth, decoder_succeeded, inspection, false)
}
/// Only callers that have independently extracted and matched a trusted sRGB
/// ICC profile may use this variant.
pub fn verify_with_matched_srgb_profile(
    source: Option<&SourceInfo>,
    output_depth: Option<u8>,
    decoder_succeeded: bool,
    inspection: Option<&str>,
) -> Validation {
    verify_original_eligibility_inner(source, output_depth, decoder_succeeded, inspection, true)
}
fn verify_original_eligibility_inner(
    source: Option<&SourceInfo>,
    output_depth: Option<u8>,
    decoder_succeeded: bool,
    inspection: Option<&str>,
    matched_srgb_profile: bool,
) -> Validation {
    let mut reasons = Vec::new();
    if !decoder_succeeded || inspection.is_none() {
        reasons.push("Independent decoder or image inspector is unavailable or failed.".into());
    }
    if source.is_none() {
        reasons.push(
            "Source dimensions, frames, alpha, precision, and color could not be verified.".into(),
        );
    }
    let (Some(source), Some(text)) = (source, inspection) else {
        return Validation {
            verified: false,
            reasons,
        };
    };
    let report = Inspection::parse(text);
    let expected_dimensions = oriented(source.width, source.height, source.orientation);
    let actual_dimensions = report
        .dimensions
        .and_then(|(w, h)| oriented(w, h, report.orientation?));
    if expected_dimensions.is_none() || actual_dimensions != expected_dimensions {
        reasons.push("Output dimensions or orientation do not match the source.".into());
    }
    if source.frames != 1 || report.still != Some(true) {
        reasons.push("Frame preservation has not been independently verified.".into());
    }
    if source.has_alpha && !source.alpha_proven_opaque && !report.has_alpha {
        reasons.push("Source alpha was not verified in the output.".into());
    }
    let expected_depth = output_depth.unwrap_or(source.depth);
    if expected_depth == 0 || report.depth.is_none_or(|depth| depth < expected_depth) {
        reasons.push("Output precision does not satisfy the expected bit depth.".into());
    }
    let gray = source.colorspace.eq_ignore_ascii_case("srgb-gray");
    let gamma_045 = source.colorspace == "RGB-gamma-0.45";
    if !(source.colorspace.eq_ignore_ascii_case("srgb") || gray || gamma_045)
        || source
            .profiles
            .iter()
            .any(|profile| !profile.eq_ignore_ascii_case("exif"))
        || (!gamma_045 && !source.source_srgb_proven)
        || !(if gamma_045 {
            report.gamma_045
        } else if gray {
            report.srgb_gray
        } else {
            report.srgb || matched_srgb_profile
        })
    {
        reasons.push("Source color/profile preservation could not be verified.".into());
    }
    Validation {
        verified: reasons.is_empty(),
        reasons,
    }
}

/// Require the independently reported JXL orientation to match exactly. Merely
/// comparing oriented dimensions cannot distinguish reflections or 180-degree
/// rotations; malformed and duplicated inspector fields fail closed.
pub fn verify_exact_orientation(report: &str, expected: u8) -> bool {
    if !(1..=8).contains(&expected) {
        return false;
    }
    let Some(value) = unique_field(report, "Orientation") else {
        return expected == 1
            && !report
                .lines()
                .any(|line| line.trim().to_ascii_lowercase().starts_with("orientation:"));
    };
    let (number, description) = value.split_once(' ').unwrap_or((value, ""));
    (description.is_empty() || (description.starts_with('(') && description.ends_with(')')))
        && number.parse::<u8>().ok() == Some(expected)
}

fn oriented(width: u32, height: u32, orientation: u8) -> Option<(u32, u32)> {
    if width == 0 || height == 0 || !(1..=8).contains(&orientation) {
        None
    } else if orientation >= 5 {
        Some((height, width))
    } else {
        Some((width, height))
    }
}

#[derive(Default)]
struct Inspection {
    dimensions: Option<(u32, u32)>,
    orientation: Option<u8>,
    depth: Option<u8>,
    still: Option<bool>,
    has_alpha: bool,
    srgb: bool,
    srgb_gray: bool,
    gamma_045: bool,
}

/// Only image-only containers may pass through an integer PNG. An extra
/// channel also has a "type:" field, but it is not a container box.
pub(crate) fn jxl_can_use_reference_png(report: &str) -> bool {
    if report.len() >= 64_000 || unique_field(report, "Have preview") != Some("0") {
        return false;
    }
    let mut lines = report.lines().map(str::trim).filter(|s| !s.is_empty());
    while let Some(line) = lines.next() {
        if line == "Box:" {
            match lines.next().and_then(|v| v.strip_prefix("type: ")) {
                Some("\"JXL \"" | "\"ftyp\"" | "\"jxlc\"" | "\"jxlp\"" | "\"jxll\"") => (),
                _ => return false,
            }
        }
    }
    true
}

/// Accept a bounded, still sRGB JXL only when the inspector describes its layout.
pub(crate) fn inspect_jxl_source(text: &str) -> Result<SourceInfo, &'static str> {
    let report = Inspection::parse(text);
    let (width, height) = report.dimensions.ok_or("JXL dimensions could not be verified")?;
    let depth = report.depth.filter(|v| matches!(v, 8 | 10 | 12 | 16)).ok_or("JXL precision is unsupported")?;
    let extra = unique_field(text, "Number of extra channels").and_then(|v| v.parse::<u32>().ok());
    if width == 0 || height == 0 || report.orientation != Some(1) || report.still != Some(true)
        || !(report.srgb || report.srgb_gray) || extra != Some(u32::from(report.has_alpha))
        || (report.has_alpha && (unique_field(text, "bits per sample").and_then(|v| v.parse::<u8>().ok()) != Some(depth)
            || !unique_field(text, "alpha premultiplied").is_some_and(|v| v.starts_with("0 ("))))
        || text.to_ascii_lowercase().contains("floating point") {
        return Err("JXL must be a still sRGB image with supported alpha and orientation");
    }
    Ok(SourceInfo { width, height, orientation: 1, frames: 1, depth,
        has_alpha: report.has_alpha, alpha_proven_opaque: !report.has_alpha,
        colorspace: if report.srgb_gray { "sRGB-gray" } else { "sRGB" }.into(),
        profiles: vec![], source_srgb_proven: true })
}

/// Reject duplicated fields instead of choosing one when tool output conflicts.
pub(crate) fn unique_field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut matches = text.lines().filter_map(|line| {
        let (key, value) = line.trim().split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then_some(value.trim())
    });
    let value = matches.next()?;
    if matches.next().is_some() {
        None
    } else {
        Some(value)
    }
}

impl Inspection {
    fn parse(text: &str) -> Self {
        let mut headers = text.lines().filter(|line| {
            let line = line.trim().to_ascii_lowercase();
            line.starts_with("jpeg xl image") || line.starts_with("jpeg xl animation")
        });
        let Some(header) = headers.next() else {
            return Self::default();
        };
        if headers.next().is_some() {
            return Self::default();
        }
        let words: Vec<&str> = header
            .split(|c: char| c.is_ascii_whitespace() || c == ',' || c == '(' || c == ')')
            .filter(|s| !s.is_empty())
            .collect();
        let dimensions = words.iter().find_map(|word| {
            let (w, h) = word.split_once('x').or_else(|| word.split_once('X'))?;
            if !w.bytes().all(|b| b.is_ascii_digit()) || !h.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
        });
        let depth = words.iter().find_map(|word| {
            let number = word
                .strip_suffix("-bit")
                .or_else(|| word.strip_suffix("-BIT"))?;
            number.parse::<u8>().ok()
        });
        let lower = text.to_ascii_lowercase();
        let has_alpha = words.iter().any(|word| {
            matches!(
                word.to_ascii_lowercase().as_str(),
                "rgba" | "rgb+alpha" | "gray+alpha" | "grayscale+alpha"
            )
        }) || lower.lines().any(|line| {
            line.trim().eq_ignore_ascii_case("type: alpha")
                || line.to_ascii_lowercase().contains("alpha channel")
        });
        let exact = |key: &str, value: &str| {
            unique_field(text, key).is_some_and(|v| v.eq_ignore_ascii_case(value))
        };
        let orientation = match unique_field(text, "Orientation") {
            Some(value) => {
                let (number, description) = value.split_once(' ').unwrap_or((value, ""));
                if !description.is_empty()
                    && !(description.starts_with('(') && description.ends_with(')'))
                {
                    None
                } else {
                    number.parse::<u8>().ok()
                }
            }
            None if !text
                .lines()
                .any(|line| line.trim().to_ascii_lowercase().starts_with("orientation:")) =>
            {
                Some(1)
            }
            None => None,
        };
        Self {
            dimensions,
            orientation,
            depth,
            still: unique_field(text, "Have animation").map(|value| value == "0"),
            has_alpha,
            gamma_045: exact("Color space", "RGB")
                && exact("White point", "D65")
                && exact("Primaries", "sRGB")
                && exact("Transfer function", "gamma(0.450000)"),
            srgb_gray: exact("Color space", "Grayscale")
                && exact("White point", "D65")
                && exact("Transfer function", "sRGB"),
            srgb: exact("Color space", "RGB")
                && exact("White point", "D65")
                && exact("Primaries", "sRGB")
                && exact("Transfer function", "sRGB"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verifies_precision_and_hdr_metadata_fail_closed() {
        let pq = "JPEG XL image, 2x1, 16-bit RGB\nTransfer function: PQ\nPrimaries: Rec.2100\nWhite point: D65\n";
        assert!(verify_high_depth(pq, 16, Some(HdrTransfer::Pq)).is_ok());
        assert!(verify_high_depth(pq, 8, Some(HdrTransfer::Pq)).is_err());
        assert!(verify_high_depth(pq, 16, Some(HdrTransfer::Hlg)).is_err());
        assert!(
            verify_high_depth(&format!("{pq}Primaries: sRGB\n"), 16, Some(HdrTransfer::Pq))
                .is_err()
        );
        assert!(verify_high_depth(pq, 16, None).is_ok());
    }
    use std::fs;
    const GOOD: &str = "JPEG XL image, 2x1, 16-bit RGBA\nHave animation: 0\nColor space: RGB\nWhite point: D65\nPrimaries: sRGB\nTransfer function: sRGB\n";
    fn source() -> SourceInfo {
        SourceInfo {
            width: 2,
            height: 1,
            orientation: 1,
            frames: 1,
            depth: 16,
            has_alpha: true,
            alpha_proven_opaque: false,
            colorspace: "sRGB".into(),
            profiles: vec!["EXIF".into()],
            source_srgb_proven: true,
        }
    }
    #[test]
    fn png_gamma_045_must_match_the_source_transfer() {
        let mut gamma = source();
        gamma.colorspace = "RGB-gamma-0.45".into();
        gamma.source_srgb_proven = false;
        let report = GOOD.replace("Transfer function: sRGB", "Transfer function: gamma(0.450000)");
        assert!(verify_original_eligibility(Some(&gamma), None, true, Some(&report)).verified);
        assert!(!verify_original_eligibility(Some(&source()), None, true, Some(&report)).verified);
        assert!(!verify_original_eligibility(Some(&gamma), None, true, Some(GOOD)).verified);
        let duplicate = format!("{report}Transfer function: sRGB\n");
        assert!(!verify_original_eligibility(Some(&gamma), None, true, Some(&duplicate)).verified);
    }

    #[test]
    fn gray_output_requires_matching_color_model_white_and_transfer() {
        let mut gray = source();
        gray.colorspace = "sRGB-gray".into();
        let report = "JPEG XL image, 2x1, 16-bit Grayscale+Alpha\nHave animation: 0\nColor space: Grayscale\nWhite point: D65\nTransfer function: sRGB\n";
        assert!(verify_original_eligibility(Some(&gray), None, true, Some(report)).verified);
        assert!(!verify_original_eligibility(Some(&gray), None, true, Some(GOOD)).verified);
        assert!(
            !verify_original_eligibility(
                Some(&gray),
                None,
                true,
                Some(&report.replace("D65", "D50"))
            )
            .verified
        );
        assert!(
            !verify_original_eligibility(
                Some(&gray),
                None,
                true,
                Some(&report.replace("sRGB", "Linear"))
            )
            .verified
        );
        assert!(!verify_original_eligibility(Some(&source()), None, true, Some(report)).verified);
    }
    #[test]
    fn accepts_complete_independent_srgb_evidence() {
        assert!(verify_original_eligibility(Some(&source()), None, true, Some(GOOD)).verified);
    }
    #[test]
    fn missing_decoder_or_source_fails_closed() {
        assert!(!verify_original_eligibility(Some(&source()), None, false, Some(GOOD)).verified);
        assert!(!verify_original_eligibility(None, None, true, Some(GOOD)).verified);
    }
    #[test]
    fn exact_orientation_rejects_same_geometry_reflections_and_ambiguity() {
        for value in 1..=8 {
            let report = format!("Orientation: {value} (test)");
            assert!(verify_exact_orientation(&report, value));
            for other in 1..=8 {
                if other != value {
                    assert!(!verify_exact_orientation(&report, other));
                }
            }
            assert!(!verify_exact_orientation(
                &format!("{report}\nOrientation: {value}"),
                value
            ));
        }
        assert!(verify_exact_orientation("No orientation field", 1));
        assert!(!verify_exact_orientation("Orientation: invalid", 1));
        assert!(!verify_exact_orientation("No orientation field", 0));
    }

    #[test]
    fn orientation_is_applied_to_both_sides() {
        let mut s = source();
        s.orientation = 6;
        let report = GOOD.replace("2x1", "1x2");
        assert!(verify_original_eligibility(Some(&s), None, true, Some(&report)).verified);
    }
    #[test]
    fn orientation_accepts_jxlinfo_description() {
        let report = format!("{GOOD}\nOrientation: 1 (Normal)");
        assert!(verify_original_eligibility(Some(&source()), None, true, Some(&report)).verified);
        let invalid = format!("{GOOD}\nOrientation: 1 garbage");
        assert!(!verify_original_eligibility(Some(&source()), None, true, Some(&invalid)).verified);
    }
    #[test]
    fn conflicting_color_and_unknown_alpha_fail_closed() {
        let report = GOOD.replace("RGBA", "RGB") + "Primaries: Rec.2100\n";
        let v = verify_original_eligibility(Some(&source()), None, true, Some(&report));
        assert!(!v.verified);
        assert!(v.reasons.iter().any(|r| r.contains("alpha")));
        assert!(v.reasons.iter().any(|r| r.contains("color")));
    }
    #[test]
    fn failed_validation_does_not_change_original() {
        let path = std::env::temp_dir().join(format!(
            "jxl-verification-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::write(&path, b"original bytes").unwrap();
        let result = verify_original_eligibility(
            Some(&source()),
            None,
            true,
            Some(&GOOD.replace("16-bit", "8-bit")),
        );
        assert!(!result.verified);
        assert_eq!(fs::read(&path).unwrap(), b"original bytes");
        fs::remove_file(path).unwrap();
    }
}
