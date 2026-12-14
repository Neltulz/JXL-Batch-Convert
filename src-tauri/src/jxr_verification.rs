//! Private JXR-to-JXL precision and color verification. Passing these checks
//! is not authority to publish output or move/delete the original: alpha,
//! metadata, race-safe publication, and original-action checks remain separate.
use crate::{
    icc_profile::{png_icc, validate_icc, verify_jxl_profile, MAX_ICC},
    jxr_decode::PreparedJxr,
    process_runner::run_tool,
    source_identity::SourceSnapshot,
};
use std::{
    ffi::OsString,
    fs::File,
    io::{self, Read},
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn unique_field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut matches = text.lines().filter_map(|line| {
        let (key, value) = line.trim().split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then_some(value.trim())
    });
    let first = matches.next()?;
    if matches.next().is_some() {
        None
    } else {
        Some(first)
    }
}
fn validate_inspection(info: &crate::jxr_decode::JxrInfo, report: &str) -> io::Result<()> {
    let mut headers = report
        .lines()
        .filter(|line| line.trim_start().starts_with("JPEG XL image,"));
    let header = headers
        .next()
        .ok_or_else(|| invalid("Missing JPEG XL image header"))?;
    if headers.next().is_some() {
        return Err(invalid("Ambiguous JPEG XL image header"));
    }
    let expected_dimensions = format!("{}x{}", info.width, info.height);
    if !header
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .any(|part| part == expected_dimensions)
    {
        return Err(invalid("JPEG XR output dimensions do not match"));
    }
    let header = header.to_ascii_lowercase();
    if (info.linear && !header.contains("32-bit float (8 exponent bits)"))
        || (!info.linear
            && !header
                .split(|c: char| c.is_ascii_whitespace() || c == ',')
                .any(|v| v == "16-bit"))
    {
        return Err(invalid("JPEG XR output precision was lost"));
    }
    if unique_field(report, "Have animation") != Some("0") {
        return Err(invalid("JPEG XR output frame count is unknown or animated"));
    }
    if info.linear && !info.has_icc {
        for (key, expected) in [
            ("Color space", "RGB"),
            ("White point", "D65"),
            ("Primaries", "sRGB"),
            ("Transfer function", "Linear"),
        ] {
            if !unique_field(report, key).is_some_and(|value| value.eq_ignore_ascii_case(expected))
            {
                return Err(invalid(
                    "JPEG XR linear scRGB color encoding was lost or ambiguous",
                ));
            }
        }
    }
    Ok(())
}

fn expected_icc(prepared: &PreparedJxr) -> io::Result<Vec<u8>> {
    let profile = if prepared.info.linear {
        let path = prepared
            .icc_path
            .as_ref()
            .ok_or_else(|| invalid("JPEG XR ICC sidecar missing"))?;
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_ICC + 1)
            .read_to_end(&mut bytes)?;
        bytes
    } else {
        png_icc(&prepared.decoded_path)?
    };
    validate_icc(&profile)?;
    Ok(profile)
}

/// Validate an unpublished JXL with independent decoder and inspector tools,
/// preserving source and output identity through both operations. The passed
/// prepared input must come from the non-preview `jxr_decode::prepare` path.
pub fn verify(
    prepared: &PreparedJxr,
    output: &Path,
    decoder: &Path,
    inspector: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<()> {
    if ![output, decoder, inspector]
        .iter()
        .all(|path| path.is_absolute())
        || timeout.is_zero()
        || timeout > Duration::from_secs(120)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid JPEG XR output verification request",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid verification deadline"))?;
    let snapshot = SourceSnapshot::capture(output, cancel)?;
    prepared.source.assert_unchanged(cancel)?;
    prepared.decoded.assert_unchanged(cancel)?;
    if let Some(icc) = &prepared.icc {
        icc.assert_unchanged(cancel)?;
    }
    let run = |tool: &Path, args: Vec<OsString>| -> io::Result<String> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "JPEG XR output verification timed out",
            ));
        }
        run_tool(tool, &args, cancel, remaining)
            .map(|v| format!("{}\n{}", v.stdout, v.stderr))
            .map_err(io::Error::other)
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
    validate_inspection(&prepared.info, &report)?;
    if prepared.info.has_icc {
        let expected = expected_icc(prepared)?;
        verify_jxl_profile(
            &expected,
            output,
            decoder,
            &prepared.directory,
            cancel,
            deadline,
        )?;
    }
    snapshot.assert_unchanged(cancel)?;
    prepared.source.assert_unchanged(cancel)?;
    prepared.decoded.assert_unchanged(cancel)?;
    if let Some(icc) = &prepared.icc {
        icc.assert_unchanged(cancel)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jxr_decode::{self, JxrInfo};
    use std::{fs, path::PathBuf};
    fn root() -> PathBuf {
        let p = std::env::temp_dir().join(format!("jxl-jxr-verify-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&p).unwrap();
        p
    }
    fn tool(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin")
            .join(name)
    }
    fn info(linear: bool) -> JxrInfo {
        JxrInfo {
            width: 4,
            height: 2,
            bit_depth: if linear { 32 } else { 8 },
            linear,
            has_icc: false,
        }
    }
    #[test]
    fn fails_closed_for_wrong_precision_color_dimensions_and_duplicate_fields() {
        let report="JPEG XL image, 4x2, 32-bit float (8 exponent bits) RGB\nHave animation: 0\nColor space: RGB\nWhite point: D65\nPrimaries: sRGB\nTransfer function: Linear\n";
        assert!(validate_inspection(&info(true), report).is_ok());
        for altered in [
            report.replace("32-bit float", "16-bit"),
            report.replace("D65", "DCI"),
            report.replace("4x2", "2x4"),
            format!("{report}White point: D65\n"),
        ] {
            assert!(validate_inspection(&info(true), &altered).is_err());
        }
    }
    #[test]
    fn real_integer_and_float_outputs_decode_and_match_metadata() {
        let (jxr, cjxl, djxl, info_tool) = (
            tool("jxr-decode.exe"),
            tool("cjxl.exe"),
            tool("djxl.exe"),
            tool("jxlinfo.exe"),
        );
        if ![&jxr, &cjxl, &djxl, &info_tool].iter().all(|p| p.is_file()) {
            eprintln!("native tools unavailable; optional test skipped");
            return;
        }
        for (name, fixture) in [
            (
                "sdr8",
                include_bytes!("../../tests/fixtures/jxr/sdr8.jxr").as_slice(),
            ),
            (
                "hdr32",
                include_bytes!("../../tests/fixtures/jxr/hdr32.jxr").as_slice(),
            ),
            (
                "profile8",
                include_bytes!("../../tests/fixtures/jxr/profile8.jxr").as_slice(),
            ),
        ] {
            let dir = root();
            let source = dir.join(format!("{name}.jxr"));
            fs::write(&source, fixture).unwrap();
            let flag = AtomicBool::new(false);
            let prepared = jxr_decode::prepare(
                &source,
                &jxr,
                &dir,
                &flag,
                Duration::from_secs(30),
                32 * 1024 * 1024,
                false,
            )
            .unwrap();
            if name == "profile8" {
                assert!(prepared.info.has_icc);
                let untagged = dir.join("untagged.jxr");
                fs::write(
                    &untagged,
                    include_bytes!("../../tests/fixtures/jxr/sdr8.jxr"),
                )
                .unwrap();
                let other = jxr_decode::prepare(
                    &untagged,
                    &jxr,
                    &dir,
                    &flag,
                    Duration::from_secs(30),
                    32 * 1024 * 1024,
                    false,
                )
                .unwrap();
                let mismatch = dir.join("mismatch.jxl");
                run_tool(
                    &cjxl,
                    &[
                        other.decoded_path.as_os_str().into(),
                        mismatch.as_os_str().into(),
                        "--distance=0".into(),
                        "--effort=1".into(),
                        "--num_threads=1".into(),
                    ],
                    &flag,
                    Duration::from_secs(30),
                )
                .unwrap();
                let error = verify(
                    &prepared,
                    &mismatch,
                    &djxl,
                    &info_tool,
                    &flag,
                    Duration::from_secs(30),
                )
                .unwrap_err();
                assert!(error.to_string().contains("ICC profiles do not match"));
                drop(other);
            }
            let output = dir.join("result.jxl");
            let mut args: Vec<OsString> = vec![
                prepared.decoded_path.as_os_str().into(),
                output.as_os_str().into(),
                "--distance=0".into(),
                "--effort=1".into(),
                "--num_threads=1".into(),
            ];
            args.extend(prepared.encoder_arguments.iter().cloned());
            run_tool(&cjxl, &args, &flag, Duration::from_secs(30)).unwrap();
            verify(
                &prepared,
                &output,
                &djxl,
                &info_tool,
                &flag,
                Duration::from_secs(30),
            )
            .unwrap();
            if name == "hdr32" {
                let roundtrip = dir.join("roundtrip.pfm");
                run_tool(
                    &djxl,
                    &[
                        output.as_os_str().into(),
                        roundtrip.as_os_str().into(),
                        "--num_threads=1".into(),
                    ],
                    &flag,
                    Duration::from_secs(30),
                )
                .unwrap();
                let expected = fs::read(&prepared.decoded_path).unwrap();
                let actual = fs::read(&roundtrip).unwrap();
                let pixels = |data: &[u8]| -> Vec<u32> {
                    let start = data
                        .iter()
                        .enumerate()
                        .filter(|(_, byte)| **byte == b'\n')
                        .nth(2)
                        .unwrap()
                        .0
                        + 1;
                    let header = std::str::from_utf8(&data[..start]).unwrap();
                    let scale = header
                        .split_whitespace()
                        .last()
                        .unwrap()
                        .parse::<f32>()
                        .unwrap();
                    assert_eq!(scale.abs(), 1.0);
                    data[start..]
                        .chunks_exact(4)
                        .map(|bytes| {
                            let bytes: [u8; 4] = bytes.try_into().unwrap();
                            if scale < 0.0 {
                                u32::from_le_bytes(bytes)
                            } else {
                                u32::from_be_bytes(bytes)
                            }
                        })
                        .collect()
                };
                assert_eq!(pixels(&actual), pixels(&expected));
            }
            assert_eq!(fs::read(&source).unwrap(), fixture);
            let err = verify(
                &prepared,
                &output,
                &dir.join("missing.exe"),
                &info_tool,
                &flag,
                Duration::from_secs(30),
            );
            assert!(err.is_err());
            assert_eq!(fs::read(&source).unwrap(), fixture);
            drop(prepared);
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
