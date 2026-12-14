//! Private AVIF-to-JXL output checks. Passing these checks does not authorize
//! publication or original-file actions: independent alpha, metadata and
//! guarded filesystem verification remain required.
use crate::{
    avif_decode::PreparedAvif,
    avif_validation::AvifColor,
    icc_profile::{png_icc, verify_jxl_profile},
    png_metadata,
    process_runner::run_tool,
    source_identity::SourceSnapshot,
    verification::{verify_high_depth, HdrTransfer},
};
use std::{
    ffi::OsString,
    fs::File,
    io::{self, Read},
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}
fn field<'a>(report: &'a str, name: &str) -> Option<&'a str> {
    let mut fields = report.lines().filter_map(|line| {
        let (key, value) = line.trim().split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then_some(value.trim())
    });
    let value = fields.next()?;
    if fields.next().is_some() {
        None
    } else {
        Some(value)
    }
}
fn dimensions(path: &Path) -> io::Result<(u32, u32)> {
    let mut header = [0; 24];
    File::open(path)?.read_exact(&mut header)?;
    if &header[..8] != b"\x89PNG\r\n\x1a\n" || &header[12..16] != b"IHDR" {
        return Err(invalid("Invalid AVIF intermediate PNG"));
    }
    let width = u32::from_be_bytes(header[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(header[20..24].try_into().unwrap());
    if width == 0 || height == 0 {
        return Err(invalid("Invalid AVIF intermediate dimensions"));
    }
    Ok((width, height))
}
fn verify_report(
    report: &str,
    dims: (u32, u32),
    color: &AvifColor,
    primaries: Option<u8>,
    transfer: Option<u8>,
    icc_verified: bool,
) -> io::Result<()> {
    let hdr = match color {
        AvifColor::Pq => Some(HdrTransfer::Pq),
        AvifColor::Hlg => Some(HdrTransfer::Hlg),
        AvifColor::EmbeddedIcc if !icc_verified => {
            return Err(invalid(
                "AVIF ICC profile preservation has not been verified",
            ))
        }
        AvifColor::EmbeddedIcc => None,
        AvifColor::Sdr => None,
    };
    verify_high_depth(report, 16, hdr).map_err(invalid)?;
    let mut headers = report
        .lines()
        .filter(|line| line.trim_start().starts_with("JPEG XL image,"));
    let header = headers
        .next()
        .ok_or_else(|| invalid("Missing JPEG XL image header"))?;
    if headers.next().is_some()
        || !header
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .any(|v| v == format!("{}x{}", dims.0, dims.1))
    {
        return Err(invalid("AVIF output dimensions do not match"));
    }
    if field(report, "Have animation") != Some("0") {
        return Err(invalid("AVIF output frame count is unknown or animated"));
    }
    let has_orientation = report.lines().any(|line| {
        line.trim_start()
            .to_ascii_lowercase()
            .starts_with("orientation:")
    });
    if has_orientation
        && !field(report, "Orientation")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("1 (Normal)"))
    {
        return Err(invalid("AVIF output orientation is unknown or changed"));
    }
    if *color == AvifColor::Sdr && !icc_verified {
        // Until other SDR color encodings are mapped and verified, refuse them.
        if primaries != Some(1) || transfer != Some(13) {
            return Err(invalid("Unsupported AVIF SDR color encoding"));
        }
        for (key, value) in [
            ("Color space", "RGB"),
            ("White point", "D65"),
            ("Primaries", "sRGB"),
            ("Transfer function", "sRGB"),
        ] {
            if !field(report, key).is_some_and(|v| v.eq_ignore_ascii_case(value)) {
                return Err(invalid("AVIF SDR color encoding was not preserved"));
            }
        }
    }
    Ok(())
}

/// Independently decode and inspect an unpublished JXL. Capture and recheck
/// identities of the source, decoded intermediate and output around both tools.
pub fn verify(
    prepared: &PreparedAvif,
    output: &Path,
    decoder: &Path,
    inspector: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<()> {
    if ![output, decoder, inspector].iter().all(|p| p.is_absolute())
        || timeout.is_zero()
        || timeout > Duration::from_secs(120)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid AVIF output verification request",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    prepared.assert_unchanged(cancel)?;
    let output_identity = SourceSnapshot::capture(output, cancel)?;
    let dims = dimensions(&prepared.intermediate)?;
    let png = png_metadata::inspect(&prepared.intermediate, cancel)?;
    if png.depth != 16 {
        return Err(invalid("AVIF intermediate precision was lost"));
    }
    let run = |tool: &Path, args: Vec<OsString>| -> io::Result<String> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "AVIF verification timed out",
            ));
        }
        let result = run_tool(tool, &args, cancel, remaining).map_err(io::Error::other)?;
        if result.stdout.len() >= 64_000 || result.stderr.len() >= 16_000 {
            return Err(invalid("AVIF verification report exceeds limit"));
        }
        Ok(format!("{}\n{}", result.stdout, result.stderr))
    };
    run(
        decoder,
        vec![
            output.as_os_str().into(),
            "--disable_output".into(),
            "--num_threads=1".into(),
        ],
    )?;
    let report = run(inspector, vec!["-v".into(), output.as_os_str().into()])?;
    let icc_verified = if png.has_icc {
        // Compare with the profile emitted by the trusted AVIF decoder.
        // Source-container profile extraction is not independently verified.
        let expected = png_icc(&prepared.intermediate)?;
        verify_jxl_profile(
            &expected,
            output,
            decoder,
            &prepared.scratch,
            cancel,
            deadline,
        )?;
        true
    } else {
        false
    };
    verify_report(
        &report,
        dims,
        &prepared.info.color,
        png.primaries,
        png.transfer,
        icc_verified,
    )?;
    output_identity.assert_unchanged(cancel)?;
    prepared.assert_unchanged(cancel)?;
    Ok(())
}

/// Narrow independent pixel verification for still, opaque, non-ICC SDR.
/// Both PNGs decode to bounded, identical 16-bit RGB samples. Passing does not
/// grant publication or original-file action; decoder scratch remains unbounded.
pub fn verify_lossless_opaque_srgb(
    prepared: &PreparedAvif,
    output: &Path,
    decoder: &Path,
    inspector: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<()> {
    verify_opaque_srgb(prepared, output, decoder, inspector, cancel, timeout, true)
}
/// For lossy output, check bounded RGB decoding, dimensions and color without
/// asserting equality of decoded sample values.
pub fn verify_lossy_opaque_srgb(
    prepared: &PreparedAvif,
    output: &Path,
    decoder: &Path,
    inspector: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<()> {
    verify_opaque_srgb(prepared, output, decoder, inspector, cancel, timeout, false)
}
fn verify_opaque_srgb(
    prepared: &PreparedAvif,
    output: &Path,
    decoder: &Path,
    inspector: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
    exact: bool,
) -> io::Result<()> {
    if prepared.info.color != AvifColor::Sdr
        || png_metadata::inspect(&prepared.intermediate, cancel)?.has_icc
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Only opaque sRGB AVIF is supported",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    verify(prepared, output, decoder, inspector, cancel, timeout)?;
    const LIMIT: usize = 8 * 1024 * 1024;
    fn pixels<R: std::io::Read>(reader: R) -> io::Result<(u32, u32, Vec<u8>)> {
        let decoder = png::Decoder::new(reader);
        let mut reader = decoder.read_info().map_err(io::Error::other)?;
        let info = reader.info();
        if info.color_type != png::ColorType::Rgb
            || info.bit_depth != png::BitDepth::Sixteen
            || reader.output_buffer_size() > LIMIT
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Only bounded 16-bit RGB AVIF is supported",
            ));
        }
        let mut bytes = vec![0; reader.output_buffer_size()];
        let frame = reader.next_frame(&mut bytes).map_err(io::Error::other)?;
        bytes.truncate(frame.buffer_size());
        Ok((frame.width, frame.height, bytes))
    }
    prepared.assert_unchanged(cancel)?;
    let source = pixels(File::open(&prepared.intermediate)?)?;
    let encoded = crate::process_runner::run_tool_binary(
        decoder,
        &[
            output.as_os_str().into(),
            "-".into(),
            "--output_format=png".into(),
            "--bits_per_sample=16".into(),
            "--num_threads=1".into(),
        ],
        cancel,
        deadline
            .checked_duration_since(Instant::now())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, "AVIF verification timed out")
            })?,
        16 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    let decoded = pixels(std::io::Cursor::new(encoded))?;
    if decoded.0 != source.0 || decoded.1 != source.1 {
        return Err(invalid("AVIF decoded dimensions differ"));
    }
    if exact && decoded.2 != source.2 {
        return Err(invalid("AVIF decoded pixels differ from JXL output"));
    }
    prepared.assert_unchanged(cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avif_decode;
    use std::{fs, path::PathBuf};
    fn tool(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin")
            .join(name)
    }
    fn root() -> PathBuf {
        let p = std::env::temp_dir().join(format!("jxl-avif-output-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&p).unwrap();
        p
    }
    #[test]
    fn reports_fail_closed_on_wrong_depth_color_and_ambiguous_fields() {
        let report="JPEG XL image, 2x2, 16-bit RGB\nHave animation: 0\nColor space: RGB\nWhite point: D65\nPrimaries: sRGB\nTransfer function: sRGB\n";
        assert!(verify_report(report, (2, 2), &AvifColor::Sdr, Some(1), Some(13), false).is_ok());
        for r in [
            report.replace("16-bit", "8-bit"),
            report.replace("2x2", "3x2"),
            report.replace("sRGB", "Linear"),
            format!("{report}Primaries: sRGB\n"),
        ] {
            assert!(verify_report(&r, (2, 2), &AvifColor::Sdr, Some(1), Some(13), false).is_err());
        }
        assert!(verify_report(report, (2, 2), &AvifColor::EmbeddedIcc, None, None, false).is_err());
    }
    #[test]
    fn real_generated_avif_preserves_source_and_verifies_jxl() {
        let (magick, avifenc, avifdec, cjxl, djxl, jxlinfo) = (
            tool("imagemagick/magick.exe"),
            tool("avifenc.exe"),
            tool("avifdec.exe"),
            tool("cjxl.exe"),
            tool("djxl.exe"),
            tool("jxlinfo.exe"),
        );
        if ![&magick, &avifenc, &avifdec, &cjxl, &djxl, &jxlinfo]
            .iter()
            .all(|p| p.is_file())
        {
            eprintln!("native tools unavailable; optional test skipped");
            return;
        }
        for (name, cicp) in [("sdr", "1/13/1"), ("pq", "9/16/9")] {
            let dir = root();
            let png = dir.join("input.png");
            let source = dir.join(format!("{name}.avif"));
            let output = dir.join("output.jxl");
            let flag = AtomicBool::new(false);
            let timeout = Duration::from_secs(30);
            run_tool(
                &magick,
                &[
                    "-size".into(),
                    "16x16".into(),
                    "gradient:red-blue".into(),
                    "-depth".into(),
                    "16".into(),
                    png.as_os_str().into(),
                ],
                &flag,
                timeout,
            )
            .unwrap();
            run_tool(
                &avifenc,
                &[
                    "--depth".into(),
                    "10".into(),
                    "--cicp".into(),
                    cicp.into(),
                    png.as_os_str().into(),
                    source.as_os_str().into(),
                ],
                &flag,
                timeout,
            )
            .unwrap();
            let original = fs::read(&source).unwrap();
            let prepared =
                avif_decode::prepare(&source, &dir, &avifdec, 1, 1024 * 1024, timeout, &flag)
                    .unwrap();
            run_tool(
                &cjxl,
                &[
                    prepared.intermediate.as_os_str().into(),
                    output.as_os_str().into(),
                    "--distance=0".into(),
                    "--effort=1".into(),
                    "--num_threads=1".into(),
                ],
                &flag,
                timeout,
            )
            .unwrap();
            verify(&prepared, &output, &djxl, &jxlinfo, &flag, timeout).unwrap();
            if name == "sdr" {
                verify_lossless_opaque_srgb(&prepared, &output, &djxl, &jxlinfo, &flag, timeout)
                    .unwrap();
                let lossy = dir.join("lossy.jxl");
                run_tool(
                    &cjxl,
                    &[
                        prepared.intermediate.as_os_str().into(),
                        lossy.as_os_str().into(),
                        "--distance=15".into(),
                        "--effort=1".into(),
                        "--num_threads=1".into(),
                    ],
                    &flag,
                    timeout,
                )
                .unwrap();
                assert!(verify_lossless_opaque_srgb(
                    &prepared, &lossy, &djxl, &jxlinfo, &flag, timeout
                )
                .is_err());
                verify_lossy_opaque_srgb(&prepared, &lossy, &djxl, &jxlinfo, &flag, timeout)
                    .unwrap();
            } else {
                assert!(verify_lossless_opaque_srgb(
                    &prepared, &output, &djxl, &jxlinfo, &flag, timeout
                )
                .is_err());
                assert!(verify_lossy_opaque_srgb(
                    &prepared, &output, &djxl, &jxlinfo, &flag, timeout
                )
                .is_err());
            }
            assert!(verify(
                &prepared,
                &output,
                &dir.join("missing.exe"),
                &jxlinfo,
                &flag,
                timeout
            )
            .is_err());
            assert_eq!(fs::read(&source).unwrap(), original);
            drop(prepared);
            fs::remove_dir_all(dir).unwrap();
        }
    }
    #[test]
    fn lossy_verifier_rejects_transparent_avif_instead_of_dropping_alpha() {
        let (avifenc, avifdec, cjxl, djxl, jxlinfo) = (
            tool("avifenc.exe"),
            tool("avifdec.exe"),
            tool("cjxl.exe"),
            tool("djxl.exe"),
            tool("jxlinfo.exe"),
        );
        if [&avifenc, &avifdec, &cjxl, &djxl, &jxlinfo]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let dir = root();
        let png = dir.join("alpha.png");
        let source = dir.join("alpha.avif");
        let output = dir.join("output.jxl");
        let flag = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        {
            let mut enc = png::Encoder::new(fs::File::create(&png).unwrap(), 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .unwrap()
                .write_image_data(&[
                    255, 0, 0, 127, 0, 255, 0, 64, 0, 0, 255, 0, 255, 255, 255, 255,
                ])
                .unwrap();
        }
        run_tool(
            &avifenc,
            &[
                "--cicp".into(),
                "1/13/1".into(),
                png.as_os_str().into(),
                source.as_os_str().into(),
            ],
            &flag,
            timeout,
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        let prepared =
            avif_decode::prepare(&source, &dir, &avifdec, 1, 1024 * 1024, timeout, &flag).unwrap();
        run_tool(
            &cjxl,
            &[
                prepared.intermediate.as_os_str().into(),
                output.as_os_str().into(),
                "--distance=1.5".into(),
                "--effort=1".into(),
                "--num_threads=1".into(),
            ],
            &flag,
            timeout,
        )
        .unwrap();
        assert!(
            verify_lossy_opaque_srgb(&prepared, &output, &djxl, &jxlinfo, &flag, timeout).is_err()
        );
        assert_eq!(fs::read(&source).unwrap(), original);
        drop(prepared);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn generated_avif_icc_matches_intermediate_and_rejects_different_output_profile() {
        let (jxr, magick, avifenc, avifdec, cjxl, djxl, jxlinfo) = (
            tool("jxr-decode.exe"),
            tool("imagemagick/magick.exe"),
            tool("avifenc.exe"),
            tool("avifdec.exe"),
            tool("cjxl.exe"),
            tool("djxl.exe"),
            tool("jxlinfo.exe"),
        );
        if ![&jxr, &magick, &avifenc, &avifdec, &cjxl, &djxl, &jxlinfo]
            .iter()
            .all(|p| p.is_file())
        {
            eprintln!("native tools unavailable; optional test skipped");
            return;
        }
        let dir = root();
        let flag = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        let source_jxr = dir.join("profile.jxr");
        fs::write(
            &source_jxr,
            include_bytes!("../../tests/fixtures/jxr/profile8.jxr"),
        )
        .unwrap();
        let source_png = dir.join("profile.png");
        let unused_icc = dir.join("source.icc");
        run_tool(
            &jxr,
            &[
                source_jxr.as_os_str().into(),
                source_png.as_os_str().into(),
                unused_icc.as_os_str().into(),
            ],
            &flag,
            timeout,
        )
        .unwrap();
        let source = dir.join("profile.avif");
        run_tool(
            &avifenc,
            &[
                "--depth".into(),
                "10".into(),
                source_png.as_os_str().into(),
                source.as_os_str().into(),
            ],
            &flag,
            timeout,
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        let prepared =
            avif_decode::prepare(&source, &dir, &avifdec, 1, 1024 * 1024, timeout, &flag).unwrap();
        assert_eq!(prepared.info.color, AvifColor::EmbeddedIcc);
        let output = dir.join("matching.jxl");
        run_tool(
            &cjxl,
            &[
                prepared.intermediate.as_os_str().into(),
                output.as_os_str().into(),
                "--distance=0".into(),
                "--effort=1".into(),
                "--num_threads=1".into(),
            ],
            &flag,
            timeout,
        )
        .unwrap();
        verify(&prepared, &output, &djxl, &jxlinfo, &flag, timeout).unwrap();
        let plain_png = dir.join("plain.png");
        run_tool(
            &magick,
            &[
                "-size".into(),
                "4x2".into(),
                "xc:red".into(),
                "-depth".into(),
                "16".into(),
                plain_png.as_os_str().into(),
            ],
            &flag,
            timeout,
        )
        .unwrap();
        let mismatch = dir.join("mismatch.jxl");
        run_tool(
            &cjxl,
            &[
                plain_png.as_os_str().into(),
                mismatch.as_os_str().into(),
                "--distance=0".into(),
                "--effort=1".into(),
                "--num_threads=1".into(),
            ],
            &flag,
            timeout,
        )
        .unwrap();
        let error = verify(&prepared, &mismatch, &djxl, &jxlinfo, &flag, timeout).unwrap_err();
        assert!(error.to_string().contains("ICC profiles do not match"));
        assert_eq!(fs::read(&source).unwrap(), before);
        drop(prepared);
        fs::remove_dir_all(dir).unwrap();
    }
}
