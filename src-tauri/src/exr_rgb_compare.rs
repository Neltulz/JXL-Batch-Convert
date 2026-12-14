//! Private bounded exact comparison of two RGB float PFM streams. Both streams
//! use PFM's bottom-up row convention; endianness is honored independently.
//! This is not an IPC endpoint or authority to alter an original.
use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
};
const LIMIT: usize = 16 * 1024 * 1024;
fn bad(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn parse(data: &[u8], width: u32, height: u32) -> io::Result<(&[u8], bool)> {
    if data.len() > LIMIT || width == 0 || height == 0 {
        return Err(bad("PFM exceeds bounds"));
    }
    let mut at = 0usize;
    let mut tokens = Vec::new();
    while tokens.len() < 4 {
        while at < data.len() && data[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while at < data.len() && !data[at].is_ascii_whitespace() {
            at += 1;
        }
        if start == at || at > 256 {
            return Err(bad("Invalid PFM header"));
        }
        tokens.push(std::str::from_utf8(&data[start..at]).map_err(|_| bad("Invalid PFM header"))?);
    }
    if tokens[0] != "PF"
        || tokens[1].parse::<u32>().ok() != Some(width)
        || tokens[2].parse::<u32>().ok() != Some(height)
    {
        return Err(bad("PFM geometry or channel mismatch"));
    }
    let scale = tokens[3]
        .parse::<f32>()
        .map_err(|_| bad("Invalid PFM scale"))?;
    if !scale.is_finite() || scale.abs() != 1.0 {
        return Err(bad("Unsupported PFM scale"));
    }
    if at >= data.len() || !data[at].is_ascii_whitespace() {
        return Err(bad("Missing PFM separator"));
    }
    at += 1;
    let size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(12))
        .ok_or_else(|| bad("PFM size overflow"))?;
    if data.len().checked_sub(at) != Some(size) {
        return Err(bad("PFM size mismatch"));
    }
    Ok((&data[at..], scale < 0.0))
}
pub fn compare(a: &[u8], b: &[u8], width: u32, height: u32, cancel: &AtomicBool) -> io::Result<()> {
    let (left, le) = parse(a, width, height)?;
    let (right, re) = parse(b, width, height)?;
    for (i, (x, y)) in left.chunks_exact(4).zip(right.chunks_exact(4)).enumerate() {
        if i % 16384 == 0 && cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "PFM comparison cancelled",
            ));
        }
        let x: [u8; 4] = x.try_into().unwrap();
        let y: [u8; 4] = y.try_into().unwrap();
        let x = if le {
            u32::from_le_bytes(x)
        } else {
            u32::from_be_bytes(x)
        };
        let y = if re {
            u32::from_le_bytes(y)
        } else {
            u32::from_be_bytes(y)
        };
        if !f32::from_bits(x).is_finite() || !f32::from_bits(y).is_finite() || x != y {
            return Err(bad("PFM float samples differ"));
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compares_endian_and_rejects_changed_or_nonfinite_samples() {
        let mut a = b"PF\n1 1\n-1.0\n".to_vec();
        let mut b = b"PF\n1 1\n1.0\n".to_vec();
        for v in [0.125f32, 0.5, 0.75] {
            a.extend(v.to_le_bytes());
            b.extend(v.to_be_bytes());
        }
        let c = AtomicBool::new(false);
        compare(&a, &b, 1, 1, &c).unwrap();
        *b.last_mut().unwrap() ^= 1;
        assert!(compare(&a, &b, 1, 1, &c).is_err());
        assert!(compare(&a, &a, 2, 1, &c).is_err());
        assert_eq!(
            compare(&a, &a, 1, 1, &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }
    #[cfg(windows)]
    #[test]
    fn real_helper_rgb_stream_matches_independent_pfm() {
        use crate::process_runner::{run_tool, run_tool_binary};
        use std::{fs, path::Path, time::Duration};
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let oiio = base.join("bin/oiiotool.exe");
        let helper = base.join("bin/exr-alpha.exe");
        let magick = base.join("bin/imagemagick/magick.exe");
        let decoder = base.join("bin/djxl.exe");
        let inspector = base.join("bin/jxlinfo.exe");
        if [&oiio, &helper, &magick, &decoder, &inspector]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-rgb-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
        let output = root.join("output.jxl");
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        run_tool(
            &oiio,
            &[
                "--create".into(),
                "2x2".into(),
                "3".into(),
                "--fill:color=0.125,0.5,0.75".into(),
                "2x2".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        let bytes = run_tool_binary(
            &helper,
            &[
                source.as_os_str().into(),
                "--color".into(),
                "linear-srgb".into(),
                "--stdout-rgb-jxl".into(),
            ],
            &cancel,
            timeout,
            LIMIT,
        )
        .unwrap();
        fs::write(&output, bytes).unwrap();
        let report = run_tool(
            &inspector,
            &["-v".into(), output.as_os_str().into()],
            &cancel,
            timeout,
        )
        .unwrap();
        crate::exr_inspection::verify_output_color(
            &format!("{}\n{}", report.stdout, report.stderr),
            crate::exr_inspection::LinearColor::Srgb,
        )
        .unwrap();
        let jxl = run_tool_binary(
            &decoder,
            &[
                output.as_os_str().into(),
                "-".into(),
                "--output_format=pfm".into(),
                "--num_threads=1".into(),
            ],
            &cancel,
            timeout,
            LIMIT,
        )
        .unwrap();
        let reference = run_tool_binary(
            &magick,
            &[
                format!("EXR:{}", source.display()).into(),
                "-define".into(),
                "quantum:format=floating-point".into(),
                "-depth".into(),
                "32".into(),
                "-type".into(),
                "TrueColor".into(),
                "PFM:-".into(),
            ],
            &cancel,
            timeout,
            LIMIT,
        )
        .unwrap();
        compare(&jxl, &reference, 2, 2, &cancel).unwrap();
        assert_eq!(fs::read(&source).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }
}
