//! Bounded advisory animation metadata. This never authorizes source actions.
use std::{fs::File, io::{self, BufReader}, path::Path, sync::atomic::AtomicBool, time::Duration};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AnimationInfo {
    pub animated: bool,
    pub frame_count: Option<u32>,
}

pub(crate) fn webp(path: &Path) -> io::Result<AnimationInfo> {
    let reader = BufReader::new(File::open(path)?);
    let mut decoder = image_webp::WebPDecoder::new(reader).map_err(io::Error::other)?;
    decoder.set_memory_limit(128 * 1024 * 1024);
    let animated = decoder.is_animated();
    let frames = if animated {
        let frames = decoder.num_frames();
        if frames == 0 { return Err(io::Error::other("WebP animation has no frames")); }
        frames
    } else { 1 };
    Ok(AnimationInfo { animated, frame_count: Some(frames) })
}

fn jxl_report(report: &str) -> Option<AnimationInfo> {
    let values: Vec<_> = report.lines().filter_map(|line| line.trim().strip_prefix("Have animation:").map(str::trim)).collect();
    let animated = match values.as_slice() { ["0"] => false, ["1"] => true, _ => return None };
    Some(AnimationInfo { animated, frame_count: if animated { None } else { Some(1) } })
}

fn avif_report(report: &str) -> Option<AnimationInfo> {
    let counts: Vec<u32> = report.lines().filter_map(|line| {
        let words: Vec<_> = line.split_whitespace().collect();
        words.windows(2).find_map(|pair| {
            let unit = pair[1].trim_matches(|c: char| !c.is_ascii_alphabetic());
            if unit == "frame" || unit == "frames" { pair[0].parse().ok() } else { None }
        })
    }).collect();
    let [count] = counts.as_slice() else { return None };
    if *count == 0 { return None; }
    if report.lines().any(|line| line.contains("Progressive Image Frames:")) {
        return Some(AnimationInfo { animated: false, frame_count: None });
    }
    if *count > 1 && !report.lines().any(|line| line.contains("Image Sequence Frames:")) { return None; }
    Some(AnimationInfo { animated: *count > 1, frame_count: Some(*count) })
}

#[cfg(windows)]
pub(crate) fn with_tool(path: &Path, extension: &str, bin: &Path, cancel: &AtomicBool) -> io::Result<AnimationInfo> {
    let (tool, args) = match extension {
        "jxl" => (bin.join("jxlinfo.exe"), vec!["-v".into(), path.as_os_str().into()]),
        "avif" => (bin.join("avifdec.exe"), vec!["--jobs".into(), "1".into(), "--size-limit".into(), "67108864".into(),
            "--dimension-limit".into(), "16384".into(), "--info".into(), "--index".into(), "0".into(), "--".into(), path.as_os_str().into()]),
        _ => return Err(io::Error::other("Unsupported animation metadata format")),
    };
    let (stdout, stderr) = crate::process_runner::run_raster_binary_limited(
        &tool, &args, cancel, Duration::from_secs(10), 64_000, 512 * 1024 * 1024, None,
    ).map_err(io::Error::other)?;
    if stderr.len() >= 16_000 { return Err(io::Error::other("Animation metadata output truncated")); }
    let output = String::from_utf8(stdout).map_err(io::Error::other)?;
    match extension {
        "jxl" => jxl_report(&output),
        "avif" => avif_report(&output),
        _ => None,
    }.ok_or_else(|| io::Error::other("Animation metadata is unavailable"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_parsers_do_not_guess_or_confuse_progressive_layers() {
        assert_eq!(jxl_report("Have animation: 1\n").unwrap().animated, true);
        assert_eq!(jxl_report("Have animation: 0\n").unwrap().frame_count, Some(1));
        assert!(jxl_report("Have animation: 1\nHave animation: 0\n").is_none());
        assert_eq!(avif_report("* 30 timescales per second, 1 second, 2 frames\n * Image Sequence Frames: (2 expected frames)\n").unwrap(), AnimationInfo { animated: true, frame_count: Some(2) });
        assert_eq!(avif_report("* 30 timescales per second, 1 second, 2 frames\n * Progressive Image Frames: (2 expected frames)\n").unwrap(), AnimationInfo { animated: false, frame_count: None });
        assert!(avif_report("* 2 frames\n").is_none());
    }
}
