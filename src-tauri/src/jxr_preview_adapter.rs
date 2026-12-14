//! Catalog-authorized, read-only JPEG XR preview. No source file actions.
use crate::{drop_intake::DropState, jxr_preview, source_identity::SourceSnapshot};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;
use std::{io, path::Path, sync::atomic::AtomicBool};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Image {
    data_url: String,
    width: u32,
    height: u32,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    interpretation: &'static str,
    preview: Image,
    source_identity: crate::source_identity::SourceIdentity,
    preview_note: &'static str,
}
pub fn inspect(
    catalog: &DropState,
    id: &str,
    helper: &Path,
    assume_srgb: bool,
    cancel: &AtomicBool,
) -> io::Result<Vec<Choice>> {
    if uuid::Uuid::parse_str(id).is_err() || !assume_srgb {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Explicit sRGB assumption and catalog ID required",
        ));
    }
    let (source, _lease) = catalog.begin_catalog_read(id).map_err(io::Error::other)?;
    if source
        .extension()
        .and_then(|s| s.to_str())
        .is_none_or(|s| !matches!(s.to_ascii_lowercase().as_str(), "jxr" | "wdp" | "hdp"))
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "JPEG XR source required",
        ));
    }
    if std::fs::metadata(&source)?.len() > 64 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "JPEG XR exceeds preview limit",
        ));
    }
    let snapshot = SourceSnapshot::capture(&source, cancel)?;
    if snapshot.identity.size > 64 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "JPEG XR exceeds preview limit",
        ));
    }
    let pin = snapshot.pin_read_only(cancel)?;
    let output = jxr_preview::render(&source, helper, assume_srgb, cancel)?;
    pin.assert_unchanged(cancel)?;
    let note = match output.color_mode {
        jxr_preview::ColorMode::AssumedSrgb => "Untagged source: sRGB was explicitly assumed.",
        jxr_preview::ColorMode::EmbeddedIcc => {
            "The embedded ICC profile was converted to sRGB for display."
        }
    };
    Ok(vec![Choice {
        interpretation: "srgb",
        preview: Image {
            data_url: format!("data:image/png;base64,{}", STANDARD.encode(output.png)),
            width: output.width,
            height: output.height,
        },
        source_identity: snapshot.identity.clone(),
        preview_note: note,
    }])
}
