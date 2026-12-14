//! Private, bounded EXR RGBA preview foundation. No renderer IPC or source action.
//! Failed stages retain their identity records for review; they are never guessed away.
use crate::{
    encoder_arguments::{encoder_arguments, EncoderSettings, OutputBitDepth},
    exr_inspection::{self, LinearColor},
    output_transaction::StagedOutput,
    source_identity::SourceSnapshot,
};
use std::{
    io::{self, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub struct Tools<'a> {
    pub helper: &'a Path,
    pub encoder: &'a Path,
    pub decoder: &'a Path,
    pub inspector: &'a Path,
}
pub struct Preview {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub identity: crate::source_identity::SourceIdentity,
    pub color: LinearColor,
}
fn unsupported(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}
fn tool_error(error: crate::process_runner::ToolError) -> io::Error {
    match error {
        crate::process_runner::ToolError::Cancelled => {
            io::Error::new(io::ErrorKind::Interrupted, "EXR preview cancelled")
        }
        crate::process_runner::ToolError::TimedOut => {
            io::Error::new(io::ErrorKind::TimedOut, "EXR preview timed out")
        }
        other => io::Error::other(other),
    }
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "EXR preview timed out"))
}

/// Caller holds the authorized catalog lease. Only root RGBA with explicit linear color is accepted.
pub fn render(
    source: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    color: LinearColor,
    layer: &str,
    settings: &EncoderSettings,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<Preview> {
    if !layer.is_empty() {
        return Err(unsupported(
            "Layered EXR preview requires additional verification",
        ));
    }
    if !matches!(color, LinearColor::Srgb | LinearColor::AcesCg) {
        return Err(unsupported("EXR color interpretation is not supported"));
    }
    if !matches!(settings.output_bit_depth, OutputBitDepth::Auto) {
        return Err(unsupported("EXR preview requires automatic output depth"));
    }
    if timeout.is_zero()
        || timeout > Duration::from_secs(120)
        || ![
            source,
            scratch,
            tools.helper,
            tools.encoder,
            tools.decoder,
            tools.inspector,
        ]
        .iter()
        .all(|v| v.is_absolute())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid EXR preview request",
        ));
    }
    let _root = crate::output_commit::journal_io::LockedDirectory::open(scratch)?;
    let _quota = crate::iff_preview_quota::acquire(scratch)?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::other("Invalid deadline"))?;
    if std::fs::metadata(source)?.len() > 64 * 1024 * 1024 {
        return Err(unsupported("EXR exceeds preview size limit"));
    }
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if snapshot.identity.size > 64 * 1024 * 1024 {
        return Err(unsupported("EXR exceeds preview size limit"));
    }
    let source_pin = snapshot.pin_read_only(cancel)?;
    let mut bytes = Vec::new();
    std::fs::File::open(source)?
        .take(1024 * 1024)
        .read_to_end(&mut bytes)?;
    let header = exr_inspection::inspect_header(&bytes, Some(color), None)
        .map_err(|_| unsupported("EXR color or channel layout requires review"))?;
    if !header.alpha
        || header.single_channel
        || header.color != color
        || u64::from(header.width) * u64::from(header.height) > 1024 * 1024
    {
        return Err(unsupported(
            "Only root RGBA EXR up to one megapixel is supported",
        ));
    }
    let estimate = crate::resource_estimate::JobResources {
        memory_bytes: 768 * 1024 * 1024,
        temporary_bytes: 80 * 1024 * 1024,
        output_bytes: 64 * 1024 * 1024,
    };
    crate::resource_monitor::probe_resources(
        scratch,
        scratch,
        estimate,
        crate::resource_estimate::JobResources {
            memory_bytes: 0,
            temporary_bytes: 0,
            output_bytes: 0,
        },
        crate::resource_monitor::ResourceReserves::default(),
    )?;
    if cancel.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "EXR preview cancelled",
        ));
    }
    let input = StagedOutput::create(
        scratch,
        &scratch.join(format!("exr-input-journal-{}", uuid::Uuid::new_v4())),
    )?;
    let color_name = if color == LinearColor::Srgb {
        "linear-srgb"
    } else {
        "acescg"
    };
    crate::stage_process::run_to_stage(
        tools.helper,
        &[
            source.as_os_str().into(),
            "--color".into(),
            color_name.into(),
            "--stdout-jxl".into(),
        ],
        &input,
        16 * 1024 * 1024,
        cancel,
        remaining(deadline)?,
    )
    .map_err(tool_error)?;
    let input_verified = input.capture_after_encoding(cancel)?;
    let input_snapshot = SourceSnapshot::capture(input.path(), cancel)?;
    if &input_snapshot.identity != input_verified.identity() {
        return Err(io::Error::other("EXR input stage changed"));
    }
    let input_pin = input_snapshot.pin_read_only(cancel)?;
    crate::process_runner::run_tool(
        tools.helper,
        &[
            source.as_os_str().into(),
            "--verify-jxl".into(),
            input.path().as_os_str().into(),
            "--exact-rgb".into(),
        ],
        cancel,
        remaining(deadline)?,
    )
    .map_err(tool_error)?;
    let candidate = StagedOutput::create(
        scratch,
        &scratch.join(format!("exr-candidate-journal-{}", uuid::Uuid::new_v4())),
    )?;
    let args: Vec<std::ffi::OsString> =
        encoder_arguments(input.path(), Path::new("-"), settings, 1, false)
            .into_iter()
            .map(Into::into)
            .collect();
    crate::stage_process::run_to_stage(
        tools.encoder,
        &args,
        &candidate,
        64 * 1024 * 1024,
        cancel,
        remaining(deadline)?,
    )
    .map_err(tool_error)?;
    let verified = candidate.capture_after_encoding(cancel)?;
    let candidate_snapshot = SourceSnapshot::capture(candidate.path(), cancel)?;
    if &candidate_snapshot.identity != verified.identity() {
        return Err(io::Error::other("EXR candidate stage changed"));
    }
    let candidate_pin = candidate_snapshot.pin_read_only(cancel)?;
    let report = crate::process_runner::run_tool(
        tools.inspector,
        &["-v".into(), candidate.path().as_os_str().into()],
        cancel,
        remaining(deadline)?,
    )
    .map_err(tool_error)?;
    exr_inspection::verify_output_color(&report.stdout, color).map_err(io::Error::other)?;
    let mut verify_args = vec![
        source.as_os_str().into(),
        "--verify-jxl".into(),
        candidate.path().as_os_str().into(),
    ];
    if settings.distance == 0.0 {
        verify_args.push("--exact-rgb".into());
    }
    if settings.alpha_distance != 0.0 {
        verify_args.push("--lossy-alpha".into());
    }
    crate::process_runner::run_tool(tools.helper, &verify_args, cancel, remaining(deadline)?)
        .map_err(tool_error)?;
    let display = crate::process_runner::run_tool_binary(
        tools.decoder,
        &[
            candidate.path().as_os_str().into(),
            "-".into(),
            "--output_format=png".into(),
            "--display_nits=203".into(),
            "--color_space=RGB_D65_SRG_Rel_SRG".into(),
            "--bits_per_sample=8".into(),
            "--num_threads=1".into(),
        ],
        cancel,
        remaining(deadline)?,
        16 * 1024 * 1024,
    )
    .map_err(tool_error)?;
    let (png, width, height) =
        crate::exr_previews::resize_display_png_to(&display, 192, 256 * 1024)?;
    candidate_pin.assert_unchanged(cancel)?;
    input_pin.assert_unchanged(cancel)?;
    source_pin.assert_unchanged(cancel)?;
    let candidate_identity = candidate_snapshot.identity.clone();
    drop(candidate_pin);
    drop(candidate_snapshot);
    drop(verified);
    crate::iff_preview_cleanup::candidate(&candidate, &candidate_identity)?;
    let input_identity = input_snapshot.identity.clone();
    drop(input_pin);
    drop(input_snapshot);
    drop(input_verified);
    crate::iff_preview_cleanup::candidate(&input, &input_identity)?;
    source_pin.assert_unchanged(cancel)?;
    Ok(Preview {
        png,
        width,
        height,
        identity: snapshot.identity.clone(),
        color,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_rgba_preview_is_bounded_identity_checked_and_rejects_unknown_layouts() {
        let root = std::env::temp_dir().join(format!("jxl-exr-bounded-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.exr");
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (oiio, helper, encoder, decoder, inspector) = (
            bin.join("oiiotool.exe"),
            bin.join("exr-alpha.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &oiio,
            &[
                "--create".into(),
                "2x2".into(),
                "4".into(),
                "--fill:color=0.125,0.5,0.75,0.5".into(),
                "2x2".into(),
                "-d".into(),
                "half".into(),
                "-o".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let before = std::fs::read(&source).unwrap();
        let settings: EncoderSettings = serde_json::from_value(
            serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap(),
        )
        .unwrap();
        let tools = || Tools {
            helper: &helper,
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        assert!(render(
            &source,
            &root,
            tools(),
            LinearColor::Srgb,
            "beauty",
            &settings,
            &cancel,
            Duration::from_secs(30)
        )
        .is_err());
        assert!(render(
            &source,
            &root,
            tools(),
            LinearColor::Srgb,
            "",
            &settings,
            &AtomicBool::new(true),
            Duration::from_secs(30)
        )
        .is_err());
        let preview = render(
            &source,
            &root,
            tools(),
            LinearColor::Srgb,
            "",
            &settings,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!((preview.width, preview.height), (2, 2));
        assert!(preview.png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(
            preview.identity,
            SourceSnapshot::capture(&source, &cancel).unwrap().identity
        );
        let aces = render(
            &source,
            &root,
            tools(),
            LinearColor::AcesCg,
            "",
            &settings,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(aces.color, LinearColor::AcesCg);
        assert_ne!(aces.png, preview.png);
        for encoded in [&preview.png, &aces.png] {
            let mut reader = png::Decoder::new(std::io::Cursor::new(encoded))
                .read_info()
                .unwrap();
            assert_eq!(reader.info().color_type, png::ColorType::Rgba);
            let mut pixels = vec![0; reader.output_buffer_size()];
            reader.next_frame(&mut pixels).unwrap();
            assert!(pixels
                .chunks_exact(4)
                .all(|pixel| (127..=128).contains(&pixel[3])));
        }
        let catalog = crate::drop_intake::DropState::default();
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&[source.clone()], &[]),
            &catalog,
        )
        .unwrap();
        let id_value = serde_json::to_value(intake).unwrap();
        let id = id_value["files"][0]["id"].as_str().unwrap();
        let choices = crate::exr_preview_adapter::inspect(
            &catalog,
            id,
            "",
            &root,
            &tools(),
            &settings,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let choices = serde_json::to_value(choices).unwrap();
        assert_eq!(choices.as_array().unwrap().len(), 2);
        assert_eq!(choices[0]["interpretation"], "linear-srgb");
        assert_eq!(choices[0]["exrSelection"]["layer"], "");
        assert_eq!(
            choices[0]["sourceIdentity"],
            serde_json::to_value(&preview.identity).unwrap()
        );
        assert!(crate::exr_preview_adapter::inspect(
            &catalog,
            id,
            "other",
            &root,
            &tools(),
            &settings,
            &cancel,
            Duration::from_secs(30)
        )
        .is_err());
        assert!(crate::exr_preview_adapter::inspect(
            &catalog,
            &uuid::Uuid::new_v4().to_string(),
            "",
            &root,
            &tools(),
            &settings,
            &cancel,
            Duration::from_secs(30)
        )
        .is_err());
        assert_eq!(std::fs::read(&source).unwrap(), before);
        assert!(std::fs::read_dir(&root)
            .unwrap()
            .filter_map(Result::ok)
            .all(|e| !e.file_name().to_string_lossy().starts_with(".jxl-stage")));
        std::fs::remove_dir_all(root).unwrap();
    }
}
