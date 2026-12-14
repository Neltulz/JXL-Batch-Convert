//! IFF interpretation metadata verification only. It does not verify pixels or
//! authorize modifying an original. Callers must revalidate source and output.
use crate::{iff_inspection::IffColor, process_runner::run_tool, source_identity::SourceSnapshot};
use std::{io, path::Path, sync::atomic::AtomicBool, time::Duration};

impl From<crate::iff_decode::IffColor> for IffColor {
    fn from(value: crate::iff_decode::IffColor) -> Self {
        match value {
            crate::iff_decode::IffColor::Srgb => Self::Srgb,
            crate::iff_decode::IffColor::LinearSrgb => Self::LinearSrgb,
            crate::iff_decode::IffColor::AcesCg => Self::AcesCg,
        }
    }
}

fn one<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut found = text.lines().filter_map(|line| {
        let (name, value) = line.trim().split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case(key)
            .then_some(value.trim())
    });
    let value = found.next()?;
    if found.next().is_some() {
        None
    } else {
        Some(value)
    }
}
fn coordinates(text: &str) -> Option<Vec<f64>> {
    let mut result = Vec::new();
    for part in text.split([',', '(', ')']) {
        if let Some(value) = part
            .trim()
            .strip_prefix("x=")
            .or_else(|| part.trim().strip_prefix("y="))
        {
            let n: f64 = value.parse().ok()?;
            if !n.is_finite() {
                return None;
            }
            result.push(n);
        }
    }
    Some(result)
}
pub fn verify_report(report: &str, color: IffColor) -> Result<(), &'static str> {
    if !one(report, "Color space").is_some_and(|v| v.eq_ignore_ascii_case("RGB")) {
        return Err("Missing or ambiguous IFF RGB color space");
    }
    let transfer = if color == IffColor::Srgb {
        "sRGB"
    } else {
        "Linear"
    };
    if !one(report, "Transfer function").is_some_and(|v| v.eq_ignore_ascii_case(transfer)) {
        return Err("IFF transfer function differs");
    }
    let white = one(report, "White point").ok_or("Missing or ambiguous IFF white point")?;
    let primaries = one(report, "Primaries").ok_or("Missing or ambiguous IFF primaries")?;
    if color != IffColor::AcesCg {
        if !white.eq_ignore_ascii_case("D65") || !primaries.eq_ignore_ascii_case("sRGB") {
            return Err("IFF primaries or white point differ");
        }
    } else {
        if !white.starts_with("Custom") || !primaries.starts_with("Custom") {
            return Err("Missing ACEScg metadata");
        }
        let mut values = coordinates(primaries).ok_or("Invalid ACEScg primaries")?;
        values.extend(coordinates(white).ok_or("Invalid ACEScg white point")?);
        let expected = [0.713, 0.293, 0.165, 0.83, 0.128, 0.044, 0.32168, 0.33767];
        if values.len() != 8
            || values
                .iter()
                .zip(expected)
                .any(|(a, b)| (*a - b).abs() > 0.000011)
        {
            return Err("ACEScg coordinates differ");
        }
    }
    Ok(())
}
pub fn inspect_jxl(
    path: &Path,
    inspector: &Path,
    color: IffColor,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<()> {
    if !path.is_absolute() || !inspector.is_absolute() || timeout.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid IFF verification request",
        ));
    }
    let snapshot = SourceSnapshot::capture(path, cancel)?;
    let output = run_tool(
        inspector,
        &["-v".into(), path.as_os_str().to_owned()],
        cancel,
        timeout,
    )
    .map_err(io::Error::other)?;
    if output.stdout.len() >= 64000 || output.stderr.len() >= 16000 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Inspector output truncated",
        ));
    }
    verify_report(&format!("{}\n{}", output.stdout, output.stderr), color)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    snapshot.assert_unchanged(cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_jxl_color_reports_for_all_interpretations() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let encoder = bin.join("cjxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        if !encoder.is_file() || !inspector.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-iff-color-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let input = root.join("input.ppm");
        std::fs::write(&input, b"P6\n1 1\n255\n\x80\x40\x20").unwrap();
        let cancel = AtomicBool::new(false);
        for color in [IffColor::Srgb, IffColor::LinearSrgb, IffColor::AcesCg] {
            let output = root.join(format!("{color:?}.jxl"));
            let args = vec![
                input.as_os_str().to_owned(),
                output.as_os_str().to_owned(),
                "--distance=0".into(),
                "-x".into(),
                format!("color_space={}", color.encoding()).into(),
            ];
            run_tool(&encoder, &args, &cancel, Duration::from_secs(30)).unwrap();
            inspect_jxl(&output, &inspector, color, &cancel, Duration::from_secs(30)).unwrap();
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    const STANDARD: &str =
        "Color space: RGB\nWhite point: D65\nPrimaries: sRGB\nTransfer function: sRGB\n";
    const ACES:&str="Color space: RGB\nWhite point: Custom (x=0.32168,y=0.33767)\nPrimaries: Custom - red(x=0.713,y=0.293), green(x=0.165,y=0.830), blue(x=0.128,y=0.044)\nTransfer function: Linear\n";
    #[test]
    fn accepts_only_matching_interpretations() {
        assert!(verify_report(STANDARD, IffColor::Srgb).is_ok());
        assert!(verify_report(
            &STANDARD.replace("sRGB\n", "Linear\n"),
            IffColor::LinearSrgb
        )
        .is_err());
        let linear = STANDARD.replace("Transfer function: sRGB", "Transfer function: Linear");
        assert!(verify_report(&linear, IffColor::LinearSrgb).is_ok());
        assert!(verify_report(ACES, IffColor::AcesCg).is_ok());
        assert!(verify_report(&ACES.replace("0.32168", "0.32100"), IffColor::AcesCg).is_err());
    }
    #[test]
    fn rejects_missing_or_ambiguous_fields() {
        assert!(verify_report("", IffColor::Srgb).is_err());
        assert!(verify_report(&format!("{STANDARD}Primaries: P3\n"), IffColor::Srgb).is_err());
        assert!(verify_report(&ACES.replace("0.713", "NaN"), IffColor::AcesCg).is_err());
    }
}
