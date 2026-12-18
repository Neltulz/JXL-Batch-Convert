//! Private bounded RGB EXR preparation and lossless verification. No IPC or original actions.
//! Windows read pins prevent ordinary concurrent replacement; pre-existing writable memory
//! mappings are not excluded. ImageMagick and the helper may share an OpenEXR
//! decoder, so matching samples do not prove independent EXR interpretation.
//! This experimental contract is not an authority to publish.
#[cfg(windows)]
mod windows {
    use crate::{
        exr_inspection::{inspect_header, verify_output_color, Header, LinearColor},
        exr_rgb_compare,
        output_transaction::{StagedOutput, VerifiedStage},
        process_runner::{run_tool, run_tool_binary},
        source_identity::SourceSnapshot,
    };
    use std::{
        ffi::OsString,
        fs::File,
        io::{self, Read},
        path::{Path, PathBuf},
        sync::atomic::AtomicBool,
        time::{Duration, Instant},
    };
    const LIMIT: usize = 16 * 1024 * 1024;
    fn bad(s: &'static str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, s)
    }
    fn remaining(deadline: Instant) -> io::Result<Duration> {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "EXR deadline expired"))
    }
    fn binary(
        tool: &Path,
        args: &[OsString],
        cancel: &AtomicBool,
        deadline: Instant,
        limit: usize,
    ) -> io::Result<Vec<u8>> {
        run_tool_binary(tool, args, cancel, remaining(deadline)?, limit).map_err(io::Error::other)
    }
    pub struct Tools<'a> {
        pub helper: &'a Path,
        pub magick: &'a Path,
        pub decoder: &'a Path,
        pub inspector: &'a Path,
    }
    pub struct PreparedRgb {
        pub path: PathBuf,
        pub header: Header,
        reference: Vec<u8>,
        source: SourceSnapshot,
        output: SourceSnapshot,
        _source_pin: crate::source_identity::ReadPin,
        _output_pin: crate::source_identity::ReadPin,
        _stage: StagedOutput,
        _verified: VerifiedStage,
    }
    impl PreparedRgb {
        pub fn verify_lossless(
            &self,
            output: &Path,
            tools: &Tools<'_>,
            exact: bool,
            timeout: Duration,
            cancel: &AtomicBool,
        ) -> io::Result<()> {
            if !exact {
                return Err(bad("Lossless verification requires exact samples"));
            }
            self.verify_output(output, tools, true, timeout, cancel)
        }
        pub fn verify_lossy(
            &self,
            output: &Path,
            tools: &Tools<'_>,
            timeout: Duration,
            cancel: &AtomicBool,
        ) -> io::Result<()> {
            self.verify_output(output, tools, false, timeout, cancel)
        }
        fn verify_output(
            &self,
            output: &Path,
            tools: &Tools<'_>,
            exact: bool,
            timeout: Duration,
            cancel: &AtomicBool,
        ) -> io::Result<()> {
            let deadline = Instant::now()
                .checked_add(timeout)
                .ok_or_else(|| bad("Invalid timeout"))?;
            self.source.assert_unchanged(cancel)?;
            self.output.assert_unchanged(cancel)?;
            let snapshot = SourceSnapshot::capture(output, cancel)?;
            let _pin = snapshot.pin_read_only(cancel)?;
            verify_jxl(
                output,
                &self.header,
                &self.reference,
                tools,
                deadline,
                cancel,
                exact,
            )?;
            snapshot.assert_unchanged(cancel)?;
            self.source.assert_unchanged(cancel)?;
            self.output.assert_unchanged(cancel)
        }
    }
    fn verify_jxl(
        path: &Path,
        header: &Header,
        reference: &[u8],
        tools: &Tools<'_>,
        deadline: Instant,
        cancel: &AtomicBool,
        exact: bool,
    ) -> io::Result<()> {
        let report = run_tool(
            tools.inspector,
            &["-v".into(), path.as_os_str().into()],
            cancel,
            remaining(deadline)?,
        )
        .map_err(io::Error::other)?;
        if report.stdout.len() >= 63_999 || report.stderr.len() >= 15_999 {
            return Err(bad("EXR inspection report truncated"));
        }
        let report = format!("{}\n{}", report.stdout, report.stderr);
        if report.to_ascii_lowercase().contains("alpha") {
            return Err(bad("Unexpected alpha channel"));
        }
        verify_output_color(&report, header.color).map_err(bad)?;
        let mut animation = report
            .lines()
            .filter_map(|line| line.trim().split_once(':'))
            .filter(|(key, _)| key.trim().eq_ignore_ascii_case("Have animation"))
            .map(|(_, v)| v.trim());
        if animation.next() != Some("0") || animation.next().is_some() {
            return Err(bad("EXR output frame count is ambiguous"));
        }
        let pfm = binary(
            tools.decoder,
            &[
                path.as_os_str().into(),
                "-".into(),
                "--output_format=pfm".into(),
                "--num_threads=1".into(),
            ],
            cancel,
            deadline,
            LIMIT,
        )?;
        if exact {
            exr_rgb_compare::compare(&pfm, reference, header.width, header.height, cancel)
        } else {
            crate::exr_samples::validate_pfm(
                std::io::Cursor::new(pfm),
                header.width,
                header.height,
                cancel,
            )
            .map(|_| ())
        }
    }
    pub fn prepare(
        source: &Path,
        scratch: &Path,
        tools: &Tools<'_>,
        color: LinearColor,
        budget: usize,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> io::Result<PreparedRgb> {
        if !source.is_absolute()
            || !scratch.is_absolute()
            || budget == 0
            || budget > LIMIT
            || timeout.is_zero()
            || [tools.helper, tools.magick, tools.decoder, tools.inspector]
                .iter()
                .any(|p| !p.is_absolute())
        {
            return Err(bad("Invalid RGB EXR request"));
        }
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| bad("Invalid timeout"))?;
        let source_snapshot = SourceSnapshot::capture(source, cancel)?;
        let source_pin = source_snapshot.pin_read_only(cancel)?;
        let mut bytes = Vec::new();
        File::open(source)?
            .take(1024 * 1024)
            .read_to_end(&mut bytes)?;
        let header =
            inspect_header(&bytes, Some(color), None).map_err(|_| bad("Unsupported EXR header"))?;
        if header.alpha || header.single_channel {
            return Err(bad("Only three-channel RGB EXR is supported"));
        }
        let sample_size = (header.width as usize)
            .checked_mul(header.height as usize)
            .and_then(|v| v.checked_mul(12))
            .and_then(|v| v.checked_add(256))
            .ok_or_else(|| bad("EXR size overflow"))?;
        if sample_size > budget {
            return Err(bad("RGB EXR exceeds the bounded reference budget"));
        }
        let color_arg = match header.color {
            LinearColor::Srgb => "linear-srgb",
            LinearColor::AcesCg => "acescg",
            LinearColor::Rec2020 => "linear-rec2020",
            LinearColor::P3D65 => "linear-p3",
        };
        let encoded = binary(
            tools.helper,
            &[
                source.as_os_str().into(),
                "--color".into(),
                color_arg.into(),
                "--stdout-rgb-jxl".into(),
            ],
            cancel,
            deadline,
            budget,
        )?;
        let mut input = OsString::from("EXR:");
        input.push(source.as_os_str());
        let reference = binary(
            tools.magick,
            &[
                "-limit".into(),
                "thread".into(),
                "1".into(),
                "-limit".into(),
                "memory".into(),
                "512MiB".into(),
                "-limit".into(),
                "map".into(),
                "1GiB".into(),
                input,
                "-define".into(),
                "quantum:format=floating-point".into(),
                "-depth".into(),
                "32".into(),
                "-type".into(),
                "TrueColor".into(),
                "PFM:-".into(),
            ],
            cancel,
            deadline,
            budget,
        )?;
        let stage = StagedOutput::create(
            scratch,
            &scratch.join(format!("rgb-journal-{}", uuid::Uuid::new_v4())),
        )?;
        #[cfg(windows)]
        crate::batch_staging::track_unfinished_intermediate(&stage)?;
        stage.write_bounded(&encoded, budget, cancel)?;
        let verified = stage.capture_after_encoding(cancel)?;
        crate::batch_staging::track_intermediate(&stage, &verified)?;
        use sha2::{Digest, Sha256};
        if verified.identity().sha256 != format!("{:x}", Sha256::digest(&encoded)) {
            return Err(bad("Stage bytes changed"));
        }
        let output = SourceSnapshot::capture(stage.path(), cancel)?;
        let output_pin = output.pin_read_only(cancel)?;
        verify_jxl(
            stage.path(),
            &header,
            &reference,
            tools,
            deadline,
            cancel,
            true,
        )?;
        source_snapshot.assert_unchanged(cancel)?;
        output.assert_unchanged(cancel)?;
        Ok(PreparedRgb {
            path: stage.path().to_owned(),
            header,
            reference,
            source: source_snapshot,
            output,
            _source_pin: source_pin,
            _output_pin: output_pin,
            _stage: stage,
            _verified: verified,
        })
    }
}
#[cfg(windows)]
#[allow(unused_imports)]
pub(crate) use windows::*;

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{exr_inspection::LinearColor, process_runner::run_tool};
    use std::{fs, path::Path, sync::atomic::AtomicBool, time::Duration};
    #[test]
    fn real_rgb_lossless_and_fail_closed_cases() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let bin = base.join("bin");
        let helper = bin.join("exr-alpha.exe");
        let magick = bin.join("imagemagick/magick.exe");
        let decoder = bin.join("djxl.exe");
        let inspector = bin.join("jxlinfo.exe");
        let oiio = bin.join("oiiotool.exe");
        let encoder = bin.join("cjxl.exe");
        if [&helper, &magick, &decoder, &inspector, &oiio, &encoder]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-rgb-pipeline-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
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
        let original = fs::read(&source).unwrap();
        let tools = Tools {
            helper: &helper,
            magick: &magick,
            decoder: &decoder,
            inspector: &inspector,
        };
        assert!(prepare(
            &source,
            &root,
            &tools,
            LinearColor::Srgb,
            16,
            timeout,
            &cancel
        )
        .is_err());
        let prepared = prepare(
            &source,
            &root,
            &tools,
            LinearColor::Srgb,
            1024 * 1024,
            timeout,
            &cancel,
        )
        .unwrap();
        assert!(fs::write(&source, b"mutated").is_err());
        assert!(fs::write(&prepared.path, b"mutated").is_err());
        prepared
            .verify_lossless(&prepared.path, &tools, true, timeout, &cancel)
            .unwrap();
        assert!(prepared
            .verify_lossless(&prepared.path, &tools, false, timeout, &cancel)
            .is_err());
        let output = root.join("output.jxl");
        run_tool(
            &encoder,
            &[
                prepared.path.as_os_str().into(),
                output.as_os_str().into(),
                "--distance=0".into(),
                "--effort=4".into(),
                "--modular=1".into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        prepared
            .verify_lossless(&output, &tools, true, timeout, &cancel)
            .unwrap();
        let other = root.join("other.exr");
        run_tool(
            &oiio,
            &[
                "--create".into(),
                "2x2".into(),
                "3".into(),
                "--fill:color=0.25,0.5,0.75".into(),
                "2x2".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                other.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        let wrong = crate::process_runner::run_tool_binary(
            &helper,
            &[
                other.as_os_str().into(),
                "--color".into(),
                "linear-srgb".into(),
                "--stdout-rgb-jxl".into(),
            ],
            &cancel,
            timeout,
            1024 * 1024,
        )
        .unwrap();
        fs::write(&output, wrong).unwrap();
        assert!(prepared
            .verify_lossless(&output, &tools, true, timeout, &cancel)
            .is_err());
        fs::write(&output, b"corrupt").unwrap();
        assert!(prepared
            .verify_lossless(&output, &tools, true, timeout, &cancel)
            .is_err());
        assert_eq!(original, fs::read(&source).unwrap());
        drop(prepared);
        fs::remove_dir_all(root).unwrap();
    }
}
