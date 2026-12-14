//! Private EXR output verification; never authorizes source-file actions.
//! Scratch path ancestry and live resource limits still require hardening.
use crate::{
    exr_decode::PreparedExr, exr_inspection::verify_output_color, exr_samples::validate_pfm,
    process_runner::run_tool, source_identity::SourceSnapshot,
};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, BufReader, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
fn bad(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn invoke(
    path: &Path,
    args: Vec<OsString>,
    deadline: Instant,
    cancel: &AtomicBool,
) -> io::Result<String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "EXR verification timed out",
        ));
    }
    let out = run_tool(path, &args, cancel, remaining).map_err(io::Error::other)?;
    if out.stdout.len() >= 64000 || out.stderr.len() >= 16000 {
        return Err(bad("EXR verifier report truncated"));
    }
    Ok(format!("{}\n{}", out.stdout, out.stderr))
}
fn skip_header(reader: &mut impl Read) -> io::Result<()> {
    let (mut inside, mut count) = (false, 0);
    for _ in 0..256 {
        let mut b = [0];
        reader.read_exact(&mut b)?;
        if b[0].is_ascii_whitespace() {
            if inside {
                inside = false;
                count += 1;
                if count == 4 {
                    return Ok(());
                }
            }
        } else {
            inside = true;
        }
    }
    Err(bad("Invalid PFM header"))
}
fn compare(a: &Path, b: &Path, w: u32, h: u32, cancel: &AtomicBool) -> io::Result<()> {
    let x = validate_pfm(File::open(a)?, w, h, cancel)?;
    let y = validate_pfm(File::open(b)?, w, h, cancel)?;
    let mut a = BufReader::new(File::open(a)?);
    let mut b = BufReader::new(File::open(b)?);
    skip_header(&mut a)?;
    skip_header(&mut b)?;
    let mut remaining = u64::from(w)
        .checked_mul(u64::from(h))
        .and_then(|v| v.checked_mul(12))
        .ok_or_else(|| bad("EXR dimensions overflow"))?;
    let (mut left, mut right) = ([0u8; 65536], [0u8; 65536]);
    while remaining > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "EXR verification cancelled",
            ));
        }
        let n = remaining.min(left.len() as u64) as usize;
        a.read_exact(&mut left[..n])?;
        b.read_exact(&mut right[..n])?;
        for (l, r) in left[..n].chunks_exact(4).zip(right[..n].chunks_exact(4)) {
            let l: [u8; 4] = l.try_into().unwrap();
            let r: [u8; 4] = r.try_into().unwrap();
            let l = if x.little_endian {
                u32::from_le_bytes(l)
            } else {
                u32::from_be_bytes(l)
            };
            let r = if y.little_endian {
                u32::from_le_bytes(r)
            } else {
                u32::from_be_bytes(r)
            };
            if l != r {
                return Err(bad("Lossless EXR RGB samples changed"));
            }
        }
        remaining -= n as u64;
    }
    Ok(())
}
pub struct Tools<'a> {
    pub decoder: &'a Path,
    pub inspector: &'a Path,
    pub exr_helper: &'a Path,
}
/// Verify output against a prepared EXR. Lossy RGB checks decode and metadata,
/// not visual fidelity. Successful verification never authorizes source removal.
pub fn verify(
    source: &Path,
    output: &Path,
    prepared: &PreparedExr,
    tools: Tools<'_>,
    layer: Option<&str>,
    exact_rgb: bool,
    exact_alpha: bool,
    max_bytes: u64,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<()> {
    if ![
        source,
        output,
        tools.decoder,
        tools.inspector,
        tools.exr_helper,
    ]
    .iter()
    .all(|p| p.is_absolute())
        || timeout.is_zero()
        || max_bytes == 0
    {
        return Err(bad("Invalid EXR verification request"));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| bad("Invalid deadline"))?;
    let source_id = SourceSnapshot::capture(source, cancel)?;
    let output_id = SourceSnapshot::capture(output, cancel)?;
    #[cfg(windows)]
    let _source_pin = source_id.pin_read_only(cancel)?;
    #[cfg(windows)]
    let _output_pin = output_id.pin_read_only(cancel)?;
    if output_id.identity.size == 0 || output_id.identity.size > max_bytes {
        return Err(bad("EXR JXL output exceeds budget"));
    }
    prepared.assert_unchanged(cancel)?;
    prepared.assert_source(source, cancel)?;
    prepared.assert_layer(layer)?;
    let report = invoke(
        tools.inspector,
        vec!["-v".into(), output.as_os_str().to_owned()],
        deadline,
        cancel,
    )?;
    verify_output_color(&report, prepared.header.color).map_err(bad)?;
    if prepared.header.alpha {
        let mut args = vec![source.as_os_str().to_owned()];
        if let Some(layer) = layer {
            args.extend(["--layer".into(), layer.into()]);
        }
        args.extend(["--verify-jxl".into(), output.as_os_str().to_owned()]);
        if exact_rgb {
            args.push("--exact-rgb".into());
        }
        if !exact_alpha {
            args.push("--lossy-alpha".into());
        }
        invoke(tools.exr_helper, args, deadline, cancel)?;
    } else {
        let dir = prepared
            .scratch_directory
            .join(format!("verify-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir)?;
        let decoded = dir.join("decoded.pfm");
        invoke(
            tools.decoder,
            vec![
                output.as_os_str().to_owned(),
                decoded.as_os_str().to_owned(),
                "--num_threads=1".into(),
            ],
            deadline,
            cancel,
        )?;
        let decoded_id = SourceSnapshot::capture(&decoded, cancel)?;
        #[cfg(windows)]
        let _decoded_pin = decoded_id.pin_read_only(cancel)?;
        if decoded_id.identity.size == 0 || decoded_id.identity.size > max_bytes {
            return Err(bad("Decoded EXR exceeds budget"));
        }
        if exact_rgb {
            compare(
                &prepared.intermediate,
                &decoded,
                prepared.header.width,
                prepared.header.height,
                cancel,
            )?;
        } else {
            validate_pfm(
                File::open(&decoded)?,
                prepared.header.width,
                prepared.header.height,
                cancel,
            )?;
        }
        decoded_id.assert_unchanged(cancel)?;
    }
    prepared.assert_unchanged(cancel)?;
    source_id.assert_unchanged(cancel)?;
    output_id.assert_unchanged(cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exr_decode;
    use crate::exr_inspection::LinearColor;
    #[test]
    fn real_rgba_intermediate_verifies_and_layer_mismatch_fails() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (oiio, helper, magick, decoder, inspector) = (
            bin.join("oiiotool.exe"),
            bin.join("exr-alpha.exe"),
            bin.join("imagemagick/magick.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if ![&oiio, &helper, &magick, &decoder, &inspector]
            .iter()
            .all(|p| p.is_file())
        {
            return;
        }
        let root =
            std::env::temp_dir().join(format!("jxl-exr-alpha-final-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
        let cancel = AtomicBool::new(false);
        run_tool(
            &oiio,
            &[
                "--create".into(),
                "2x2".into(),
                "4".into(),
                "--fill:color=0.125,0.5,2.0,0.5".into(),
                "2x2".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                source.as_os_str().to_owned(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        let prepared = exr_decode::prepare_exr(
            &source,
            &root,
            exr_decode::Tools {
                exr_helper: &helper,
                oiio: &oiio,
                image_magick: &magick,
                decoder: &decoder,
                inspector: &inspector,
            },
            Some(LinearColor::Srgb),
            None,
            1,
            1024 * 1024,
            Duration::from_secs(30),
            &cancel,
        )
        .unwrap();
        let run = |layer| {
            verify(
                &source,
                &prepared.intermediate,
                &prepared,
                Tools {
                    decoder: &decoder,
                    inspector: &inspector,
                    exr_helper: &helper,
                },
                layer,
                true,
                true,
                1024 * 1024,
                Duration::from_secs(30),
                &cancel,
            )
        };
        run(None).unwrap();
        assert!(run(Some("other")).is_err());
        assert_eq!(before, fs::read(&source).unwrap());
        drop(prepared);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_lossless_rgb_output_and_wrong_source() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (oiio, helper, magick, decoder, inspector, encoder) = (
            bin.join("oiiotool.exe"),
            bin.join("exr-alpha.exe"),
            bin.join("imagemagick/magick.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
            bin.join("cjxl.exe"),
        );
        if ![&oiio, &helper, &magick, &decoder, &inspector, &encoder]
            .iter()
            .all(|p| p.is_file())
        {
            return;
        }
        let root =
            std::env::temp_dir().join(format!("jxl-exr-final-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
        let output = root.join("output.jxl");
        let cancel = AtomicBool::new(false);
        run_tool(
            &oiio,
            &[
                "--create".into(),
                "2x2".into(),
                "3".into(),
                "--fill:color=0.125,0.5,2.0".into(),
                "2x2".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                source.as_os_str().to_owned(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        let prepared = exr_decode::prepare_exr(
            &source,
            &root,
            exr_decode::Tools {
                exr_helper: &helper,
                oiio: &oiio,
                image_magick: &magick,
                decoder: &decoder,
                inspector: &inspector,
            },
            Some(LinearColor::Srgb),
            None,
            1,
            1024 * 1024,
            Duration::from_secs(30),
            &cancel,
        )
        .unwrap();
        let mut args = vec![
            prepared.intermediate.as_os_str().to_owned(),
            output.as_os_str().to_owned(),
            "--distance=0".into(),
            "--effort=4".into(),
            "--modular=1".into(),
        ];
        args.extend(prepared.encoder_arguments.iter().map(OsString::from));
        run_tool(&encoder, &args, &cancel, Duration::from_secs(30)).unwrap();
        let run = |src: &Path| {
            verify(
                src,
                &output,
                &prepared,
                Tools {
                    decoder: &decoder,
                    inspector: &inspector,
                    exr_helper: &helper,
                },
                None,
                true,
                true,
                1024 * 1024,
                Duration::from_secs(30),
                &cancel,
            )
        };
        run(&source).unwrap();
        let lossy = root.join("lossy.jxl");
        let mut lossy_args = vec![
            prepared.intermediate.as_os_str().to_owned(),
            lossy.as_os_str().to_owned(),
            "--distance=1".into(),
            "--effort=4".into(),
        ];
        lossy_args.extend(prepared.encoder_arguments.iter().map(OsString::from));
        run_tool(&encoder, &lossy_args, &cancel, Duration::from_secs(30)).unwrap();
        verify(
            &source,
            &lossy,
            &prepared,
            Tools {
                decoder: &decoder,
                inspector: &inspector,
                exr_helper: &helper,
            },
            None,
            false,
            true,
            1024 * 1024,
            Duration::from_secs(30),
            &cancel,
        )
        .unwrap();
        fs::write(&lossy, b"not a jxl").unwrap();
        assert!(verify(
            &source,
            &lossy,
            &prepared,
            Tools {
                decoder: &decoder,
                inspector: &inspector,
                exr_helper: &helper
            },
            None,
            false,
            true,
            1024 * 1024,
            Duration::from_secs(30),
            &cancel
        )
        .is_err());
        let other = root.join("other.exr");
        fs::copy(&source, &other).unwrap();
        assert!(run(&other).is_err());
        fs::write(&output, b"corrupt jxl").unwrap();
        assert!(run(&source).is_err());
        assert_eq!(fs::read(&source).unwrap(), original);
        drop(prepared);
        fs::remove_dir_all(root).unwrap();
    }
}
