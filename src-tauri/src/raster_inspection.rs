//! Parse bounded ImageMagick inspection data before preparing a raster input.
//! This does not decode, verify output, or authorize original-file actions.

#[derive(Debug, PartialEq, Eq)]
pub struct RasterFrame {
    pub width: u32,
    pub height: u32,
    pub depth: u8,
    pub colorspace: String,
    pub profiles: String,
    pub index: usize,
}

pub fn select_frame(coder: &str, report: &str) -> Result<RasterFrame, &'static str> {
    if report.len() > 64_000 {
        return Err("Raster inspection output is too large");
    }
    let coder = coder.to_ascii_uppercase();
    let document = matches!(coder.as_str(), "PSD" | "PSB");
    let icon = matches!(coder.as_str(), "ICO" | "CUR");
    let mut frames = Vec::new();
    for (index, line) in report
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        if index >= 10_000 {
            return Err("Too many image frames");
        }
        let parts: Vec<_> = line.trim().split('|').collect();
        if parts.len() < 5 {
            return Err("Could not inspect this image");
        }
        let width = parts[0].parse::<u32>().map_err(|_| "Invalid image width")?;
        let height = parts[1]
            .parse::<u32>()
            .map_err(|_| "Invalid image height")?;
        let depth = parts[2].parse::<u8>().map_err(|_| "Invalid image depth")?;
        if width == 0 || height == 0 || depth == 0 {
            return Err("Invalid image dimensions or depth");
        }
        frames.push((
            RasterFrame {
                width,
                height,
                depth,
                colorspace: parts[3].into(),
                profiles: parts[4].into(),
                index,
            },
            parts.get(5).copied().unwrap_or("").to_owned(),
        ));
    }
    if frames.is_empty() {
        return Err("Could not inspect this image");
    }
    if frames.len() > 1 && !document && !icon {
        return Err("Multiple frames require separate images");
    }
    let selected = if icon {
        frames.iter().enumerate().fold(0, |best, (i, (frame, _))| {
            let area = |f: &RasterFrame| u64::from(f.width) * u64::from(f.height);
            if area(frame) > area(&frames[best].0) {
                i
            } else {
                best
            }
        })
    } else {
        0
    };
    let (frame, cicp) = frames.swap_remove(selected);
    if frame.depth > 16 {
        return Err("Floating-point or high-range raster requires a dedicated pipeline");
    }
    if coder == "HEIC" && !frame.profiles.to_ascii_lowercase().contains("icc") {
        let mut parts = cicp.split('/');
        let primaries = parts.next().and_then(|v| v.parse::<u8>().ok());
        let transfer = parts.next().and_then(|v| v.parse::<u8>().ok());
        if primaries != Some(1) || !matches!(transfer, Some(1 | 6 | 13)) {
            return Err("Unprofiled wide-gamut or HDR HEIC requires a dedicated pipeline");
        }
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chooses_largest_icon_but_rejects_ordinary_multiframe() {
        let report = "16|16|8|sRGB||\n64|64|8|sRGB||\n";
        assert_eq!(select_frame("ico", report).unwrap().index, 1);
        assert!(select_frame("tiff", report).is_err());
        assert_eq!(select_frame("psd", report).unwrap().index, 0);
        assert_eq!(
            select_frame("ico", "16|16|8|sRGB||\n16|16|8|sRGB||\n")
                .unwrap()
                .index,
            0
        );
    }
    #[test]
    fn rejects_high_precision_and_unprofiled_hdr_heic() {
        assert!(select_frame("tiff", "2|2|32|RGB||").is_err());
        assert!(select_frame("heic", "2|2|10|RGB||9/16").is_err());
        assert!(select_frame("heic", "2|2|10|RGB||1/13").is_ok());
        assert!(select_frame("heic", "2|2|10|RGB|icc|").is_ok());
    }
    #[test]
    fn malformed_reports_fail_closed() {
        assert!(select_frame("png", "0|2|8|sRGB||").is_err());
        assert!(select_frame("png", "garbage").is_err());
        assert!(select_frame("png", &"x".repeat(64001)).is_err());
    }
}
