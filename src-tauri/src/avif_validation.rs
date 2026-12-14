//! Validate avifdec's reported source metadata against a 16-bit PNG intermediate.
//! Independent decode, source identity and output verification remain required.
use crate::png_metadata::PngMetadata;

#[derive(Debug, PartialEq, Eq)]
pub enum AvifColor {
    Pq,
    Hlg,
    EmbeddedIcc,
    Sdr,
}
#[derive(Debug, PartialEq, Eq)]
pub struct AvifInfo {
    pub source_depth: u8,
    pub color: AvifColor,
}

fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut matches = text.lines().filter_map(|line| {
        let (name, value) = line.trim().split_once(':')?;
        name.trim()
            .trim_start_matches('*')
            .trim()
            .eq_ignore_ascii_case(key)
            .then_some(value.trim())
    });
    let first = matches.next()?;
    if matches.next().is_some() {
        None
    } else {
        Some(first)
    }
}

/// The caller must pin the source identity and revalidate this advisory hint
/// against the full decode before publication.
pub(crate) fn reported_source_depth(report: &str) -> Option<u8> {
    if report.len() > 64_000 {
        return None;
    }
    field(report, "Bit Depth")?
        .parse()
        .ok()
        .filter(|v| [8, 10, 12, 16].contains(v))
}

pub fn validate(report: &str, png: &PngMetadata) -> Result<AvifInfo, &'static str> {
    if report.len() > 64_000 {
        return Err("AVIF inspection output is too large");
    }
    let words: Vec<_> = report.split_whitespace().collect();
    let frames: Vec<_> = words
        .windows(2)
        .filter_map(|pair| {
            let word = pair[1].trim_matches(|c: char| !c.is_ascii_alphabetic());
            if word.eq_ignore_ascii_case("frame") || word.eq_ignore_ascii_case("frames") {
                pair[0].parse::<u32>().ok()
            } else {
                None
            }
        })
        .collect();
    if frames != [1] {
        return Err("Only still-image AVIF is supported");
    }
    if !field(report, "Gain map").is_some_and(|v| v.eq_ignore_ascii_case("absent")) {
        return Err("AVIF gain maps are unsupported or unknown");
    }
    let depth = field(report, "Bit Depth")
        .and_then(|v| v.parse::<u8>().ok())
        .filter(|v| [8, 10, 12, 16].contains(v))
        .ok_or("Unknown AVIF bit depth")?;
    if png.depth != 16 {
        return Err("AVIF intermediate lost precision");
    }
    if !png.has_icc {
        let primaries = field(report, "Color Primaries")
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse::<u8>().ok());
        let transfer = field(report, "Transfer Char.")
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse::<u8>().ok());
        if png.primaries.is_none_or(|v| v == 0 || v == 2)
            || png.transfer.is_none_or(|v| v == 0 || v == 2)
            || png.primaries != primaries
            || png.transfer != transfer
        {
            return Err("AVIF color metadata is unknown or changed");
        }
        if matches!(png.transfer, Some(16 | 18)) && png.primaries != Some(9) {
            return Err("HDR AVIF requires BT.2020 primaries");
        }
    }
    let color = match png.transfer {
        Some(16) => AvifColor::Pq,
        Some(18) => AvifColor::Hlg,
        _ if png.has_icc => AvifColor::EmbeddedIcc,
        _ => AvifColor::Sdr,
    };
    Ok(AvifInfo {
        source_depth: depth,
        color,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn png() -> PngMetadata {
        PngMetadata {
            depth: 16,
            primaries: Some(9),
            transfer: Some(16),
            has_icc: false,
        }
    }
    const REPORT: &str = "Decoded 1 frame\nGain map: Absent\nBit Depth: 10\nColor Primaries: 9\nTransfer Char.: 16\n";
    #[test]
    fn accepts_verified_pq() {
        assert_eq!(
            validate(REPORT, &png()).unwrap(),
            AvifInfo {
                source_depth: 10,
                color: AvifColor::Pq
            }
        );
    }
    #[test]
    fn rejects_lost_color_depth_animation_and_gain_maps() {
        assert!(validate(&REPORT.replace("1 frame", "2 frames"), &png()).is_err());
        assert!(validate(&REPORT.replace("Absent", "Present"), &png()).is_err());
        let mut p = png();
        p.depth = 8;
        assert!(validate(REPORT, &p).is_err());
        p.depth = 16;
        p.primaries = Some(1);
        assert!(validate(REPORT, &p).is_err());
    }
    #[test]
    fn rejects_ambiguous_metadata() {
        assert!(validate(&format!("{REPORT}Bit Depth: 8\n"), &png()).is_err());
        assert!(validate("nonsense", &png()).is_err());
    }
    #[test]
    fn inspects_real_avif_decoder_output_when_tools_are_available() {
        use std::{fs, path::Path, sync::atomic::AtomicBool, time::Duration};
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let magick = bin.join("imagemagick/magick.exe");
        let encoder = bin.join("avifenc.exe");
        let decoder = bin.join("avifdec.exe");
        if !magick.is_file() || !encoder.is_file() || !decoder.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-avif-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let original = root.join("source.png");
        let avif = root.join("source.avif");
        let decoded = root.join("decoded.png");
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "2x2".into(),
                "xc:red".into(),
                original.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        crate::process_runner::run_tool(
            &encoder,
            &[
                "--cicp".into(),
                "1/13/6".into(),
                original.as_os_str().into(),
                avif.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let before = fs::read(&avif).unwrap();
        let output = crate::process_runner::run_tool(
            &decoder,
            &[
                "--depth".into(),
                "16".into(),
                "--jobs".into(),
                "1".into(),
                "--png-compress".into(),
                "0".into(),
                "--".into(),
                avif.as_os_str().into(),
                decoded.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let metadata = crate::png_metadata::inspect(&decoded, &cancel).unwrap();
        let info = validate(&format!("{}\n{}", output.stdout, output.stderr), &metadata).unwrap();
        assert_eq!(info.color, AvifColor::Sdr);
        assert_eq!(before, fs::read(&avif).unwrap());
        fs::remove_dir_all(root).unwrap();
    }
}
