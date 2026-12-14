//! Catalog-authorized, private EXR preview adapter. No commands are registered.
use crate::{
    drop_intake::DropState, encoder_arguments::EncoderSettings, exr_bounded_preview,
    exr_inspection::LinearColor, source_identity::SourceSnapshot,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;
use std::{
    io,
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    layer: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    data_url: String,
    width: u32,
    height: u32,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    interpretation: &'static str,
    preview: Option<Image>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preview_error: Option<String>,
    exr_selection: Selection,
    source_identity: crate::source_identity::SourceIdentity,
}

pub fn inspect(
    catalog: &DropState,
    file_id: &str,
    layer: &str,
    scratch: &Path,
    tools: &exr_bounded_preview::Tools<'_>,
    settings: &EncoderSettings,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<Vec<Choice>> {
    if uuid::Uuid::parse_str(file_id).is_err() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid catalog ID",
        ));
    }
    if !layer.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Layered EXR requires review",
        ));
    }
    let (source, _lease) = catalog
        .begin_catalog_read(file_id)
        .map_err(io::Error::other)?;
    if source
        .extension()
        .and_then(|s| s.to_str())
        .is_none_or(|s| !s.eq_ignore_ascii_case("exr"))
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "EXR source required",
        ));
    }
    if timeout.is_zero()
        || timeout > Duration::from_secs(120)
        || std::fs::metadata(&source)?.len() > 64 * 1024 * 1024
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "EXR preview exceeds limits",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::other("Invalid preview deadline"))?;
    let snapshot = SourceSnapshot::capture(&source, cancel)?;
    if snapshot.identity.size > 64 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "EXR preview exceeds limits",
        ));
    }
    let pin = snapshot.pin_read_only(cancel)?;
    let mut result = Vec::new();
    for (label, color) in [
        ("linear-srgb", LinearColor::Srgb),
        ("acescg", LinearColor::AcesCg),
    ] {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|value| !value.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "EXR preview timed out"))?;
        let output = exr_bounded_preview::render(
            &source,
            scratch,
            exr_bounded_preview::Tools {
                helper: tools.helper,
                encoder: tools.encoder,
                decoder: tools.decoder,
                inspector: tools.inspector,
            },
            color,
            layer,
            settings,
            cancel,
            remaining,
        );
        let (preview, preview_error) = match output {
            Ok(output) if output.identity == snapshot.identity => (
                Some(Image {
                    data_url: format!("data:image/png;base64,{}", STANDARD.encode(output.png)),
                    width: output.width,
                    height: output.height,
                }),
                None,
            ),
            Ok(_) => return Err(io::Error::other("Source changed during EXR preview")),
            Err(error) if error.kind() == io::ErrorKind::Unsupported => {
                (None, Some(error.to_string()))
            }
            Err(error) => return Err(error),
        };
        pin.assert_unchanged(cancel)?;
        result.push(Choice {
            interpretation: label,
            preview,
            preview_error,
            exr_selection: Selection {
                layer: layer.to_owned(),
            },
            source_identity: snapshot.identity.clone(),
        });
    }
    Ok(result)
}
