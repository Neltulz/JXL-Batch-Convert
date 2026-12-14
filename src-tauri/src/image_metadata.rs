//! Parsing of reported *source* precision and transfer characteristics.
//!
//! These parsers are not evidence that an output is verified or that a source
//! may be moved or deleted. Inspection tools and their input/output still need
//! to be validated by the conversion pipeline.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HdrTransfer {
    Pq,
    Hlg,
    ScRgb,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ImageProperties {
    pub bit_depth: Option<u8>,
    pub hdr: Option<HdrTransfer>,
}

pub fn properties(depth: Option<u32>, transfer: Option<u32>) -> ImageProperties {
    ImageProperties {
        bit_depth: depth.filter(|n| (1..=64).contains(n)).map(|n| n as u8),
        hdr: match transfer {
            Some(16) => Some(HdrTransfer::Pq),
            Some(18) => Some(HdrTransfer::Hlg),
            _ => None,
        },
    }
}

fn number_after_label(input: &str, label: &str) -> Option<u32> {
    let lower = input.to_ascii_lowercase();
    let start = lower.find(label)? + label.len();
    let suffix = lower
        .get(start..)?
        .trim_start_matches(|c: char| c.is_ascii_whitespace());
    let suffix = suffix
        .strip_prefix(':')?
        .trim_start_matches(|c: char| c.is_ascii_whitespace());
    let digits: String = suffix.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Parse the output of `avifdec --info`.
pub fn parse_avif_properties(info: &str) -> ImageProperties {
    properties(
        number_after_label(info, "bit depth"),
        number_after_label(info, "transfer char."),
    )
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Parse verbose `jxlinfo` output; bit depth is per channel, not pixel total.
pub fn parse_jxl_properties(info: &str) -> ImageProperties {
    let lower = info.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut depth = None;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !word_byte(bytes[i - 1])) {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if bytes.get(i..i + 4) == Some(b"-bit")
                && (i + 4 == bytes.len() || !word_byte(bytes[i + 4]))
            {
                depth = lower[start..i].parse().ok();
                break;
            }
        } else {
            i += 1;
        }
    }
    let transfer = lower.find("transfer function:").and_then(|i| {
        let value = lower[i + "transfer function:".len()..]
            .trim_start_matches(|c: char| c.is_ascii_whitespace());
        let word: String = value
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        match word.as_str() {
            "pq" => Some(16),
            "hlg" => Some(18),
            _ => None,
        }
    });
    properties(depth, transfer)
}

/// Parse ImageMagick's `%z|%[heic:cicp]` source inspection. Sun raster's
/// reported Q16 is a working precision, so it must not be labeled as source 16.
pub fn parse_identify_properties(info: &str, extension: &str) -> ImageProperties {
    let mut pieces = info.trim().split('|');
    let depth = pieces
        .next()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .and_then(|d| {
            if d.is_finite() && d.fract() == 0.0 && d >= 0.0 && d <= u32::MAX as f64 {
                Some(d as u32)
            } else {
                None
            }
        });
    let transfer = pieces
        .next()
        .and_then(|s| s.split('/').nth(1))
        .and_then(|s| s.trim().parse().ok());
    let depth = if matches!(extension.to_ascii_lowercase().as_str(), ".ras" | ".sun") {
        depth.map(|d| d.min(8))
    } else {
        depth
    };
    properties(depth, transfer)
}

pub fn image_property_tag(info: ImageProperties) -> String {
    let mut tags = Vec::new();
    if let Some(hdr) = info.hdr {
        tags.push(format!(
            "HDR-{}",
            match hdr {
                HdrTransfer::Pq => "PQ",
                HdrTransfer::Hlg => "HLG",
                HdrTransfer::ScRgb => "scRGB",
            }
        ));
    }
    if let Some(depth @ 10..=64) = info.bit_depth {
        tags.push(format!("src-{depth}bit"));
    }
    if tags.is_empty() {
        String::new()
    } else {
        format!(" [{}]", tags.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn avif_transfer_and_depth_are_parsed_independently() {
        assert_eq!(
            parse_avif_properties("Bit Depth : 10\nTransfer Char. : 16"),
            ImageProperties {
                bit_depth: Some(10),
                hdr: Some(HdrTransfer::Pq)
            }
        );
        assert_eq!(
            parse_avif_properties("BIT DEPTH: 12\nTRANSFER CHAR.: 18").hdr,
            Some(HdrTransfer::Hlg)
        );
        assert_eq!(
            parse_avif_properties("Bit Depth: 10\nTransfer Char.: 13").hdr,
            None
        );
        assert_eq!(
            parse_avif_properties("embedded ICC profile"),
            ImageProperties::default()
        );
    }
    #[test]
    fn jxl_reports_only_valid_depth_and_known_transfers() {
        assert_eq!(
            parse_jxl_properties("JPEG XL image, 16-bit RGB\nTransfer function: PQ"),
            ImageProperties {
                bit_depth: Some(16),
                hdr: Some(HdrTransfer::Pq)
            }
        );
        assert_eq!(
            parse_jxl_properties("10-bit RGB\nTransfer function: hlg").hdr,
            Some(HdrTransfer::Hlg)
        );
        assert_eq!(
            parse_jxl_properties("8-bit RGB\nTransfer function: sRGB").bit_depth,
            Some(8)
        );
        assert_eq!(
            parse_jxl_properties("prefix16-bitfoo\nTransfer function: PQextra"),
            ImageProperties::default()
        );
        assert_eq!(parse_jxl_properties("65-bit RGB").bit_depth, None);
    }
    #[test]
    fn tags_preserve_source_precision_and_hdr_label() {
        assert_eq!(
            image_property_tag(ImageProperties {
                bit_depth: Some(16),
                hdr: Some(HdrTransfer::ScRgb)
            }),
            " [HDR-scRGB src-16bit]"
        );
        assert_eq!(
            image_property_tag(ImageProperties {
                bit_depth: Some(8),
                hdr: None
            }),
            ""
        );
        assert_eq!(
            image_property_tag(properties(Some(12), Some(18))),
            " [HDR-HLG src-12bit]"
        );
    }
    #[test]
    fn identify_caps_sun_and_preserves_hdr() {
        assert_eq!(
            parse_identify_properties("16|9/16/9", ".SUN"),
            ImageProperties {
                bit_depth: Some(8),
                hdr: Some(HdrTransfer::Pq)
            }
        );
        assert_eq!(
            parse_identify_properties("12|9/18/9", ".heic"),
            ImageProperties {
                bit_depth: Some(12),
                hdr: Some(HdrTransfer::Hlg)
            }
        );
        assert_eq!(
            parse_identify_properties("invalid", ".png"),
            ImageProperties::default()
        );
        assert_eq!(
            parse_identify_properties("1.5", ".png"),
            ImageProperties::default()
        );
    }
}
