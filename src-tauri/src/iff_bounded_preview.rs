//! Private catalog-authorized IFF preview adapter. It is not an IPC handler.
//! This is not a promise that every previewed layout can be converted.
use crate::{
    drop_intake::DropState,
    encoder_arguments::EncoderSettings,
    iff_safe_preview::{self, AlphaAssociation, Tools},
    source_identity::{SourceIdentity, SourceSnapshot},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    sync::atomic::AtomicBool,
    time::Duration,
};

const MAX_SOURCE: u64 = 16 * 1024 * 1024;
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
    preview: Image,
    source_identity: SourceIdentity,
    #[serde(skip_serializing_if = "Option::is_none")]
    iff_alpha: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preview_note: Option<String>,
}

/// Internal callers select trusted bundled tools and an app-owned scratch root.
/// A catalog read lease is held throughout; no file action is authorized.
pub fn inspect(
    catalog: &DropState,
    file_id: &str,
    scratch: &Path,
    tools: Tools<'_>,
    settings: &EncoderSettings,
    alpha: Option<AlphaAssociation>,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<Vec<Choice>> {
    if uuid::Uuid::parse_str(file_id).is_err() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid file identifier",
        ));
    }
    let (path, _lease) = catalog
        .begin_catalog_read(file_id)
        .map_err(io::Error::other)?;
    inspect_source(&path, scratch, tools, settings, alpha, cancel, timeout)
}

/// Caller must hold the catalog read lease for the entire call.
pub(crate) fn inspect_source(
    path: &Path,
    scratch: &Path,
    tools: Tools<'_>,
    settings: &EncoderSettings,
    alpha: Option<AlphaAssociation>,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<Vec<Choice>> {
    if path
        .extension()
        .and_then(|s| s.to_str())
        .is_none_or(|s| !s.eq_ignore_ascii_case("iff"))
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "IFF source required",
        ));
    }
    if std::fs::metadata(&path)?.len() > MAX_SOURCE {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "IFF exceeds preview limit",
        ));
    }
    let source = SourceSnapshot::capture(&path, cancel)?;
    if source.identity.size > MAX_SOURCE {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "IFF exceeds preview limit",
        ));
    }
    let pin = source.pin_read_only(cancel)?;
    let mut bytes = Vec::new();
    File::open(&path)?
        .take(MAX_SOURCE + 1)
        .read_to_end(&mut bytes)?;
    let (previews, note) = if let Ok(image) = crate::iff_rgb_verify::decode(&bytes) {
        if alpha.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Alpha selection is not applicable to RGB8 IFF",
            ));
        }
        let scaled = image.width > 1024 || image.height > 1024;
        (
            iff_safe_preview::render(&path, scratch, tools, settings, cancel, timeout)?,
            scaled.then_some("Preview is scaled for display.".to_string()),
        )
    } else if crate::iff_rgb_verify::decode_rgba16(&bytes).is_ok() {
        let association = alpha.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Choose straight or premultiplied alpha before previewing RGBA16 IFF",
            )
        })?;
        let note = match association { AlphaAssociation::Straight => "Straight-alpha RGBA16 preview; supported only by the limited lossless converter.", AlphaAssociation::Premultiplied => "Premultiplied RGBA16 conversion is not supported; zero-alpha RGB cannot be recovered." };
        (
            iff_safe_preview::render_rgba16(
                &path,
                scratch,
                tools,
                settings,
                association,
                cancel,
                timeout,
            )?,
            Some(note.to_string()),
        )
    } else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "IFF layout is not supported by the bounded preview",
        ));
    };
    pin.assert_unchanged(cancel)?;
    source.assert_unchanged(cancel)?;
    Ok(previews
        .into_iter()
        .map(|p| Choice {
            interpretation: match p.interpretation {
                crate::iff_inspection::IffColor::Srgb => "srgb",
                crate::iff_inspection::IffColor::LinearSrgb => "linear-srgb",
                crate::iff_inspection::IffColor::AcesCg => "acescg",
            },
            preview: Image {
                data_url: format!("data:image/png;base64,{}", STANDARD.encode(p.png)),
                width: p.width,
                height: p.height,
            },
            source_identity: source.identity.clone(),
            iff_alpha: alpha.map(|v| match v {
                AlphaAssociation::Straight => "straight",
                AlphaAssociation::Premultiplied => "premultiplied",
            }),
            preview_note: note.clone(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn rgba16_requires_explicit_alpha_and_reports_preview_only() {
        let root = std::env::temp_dir().join(format!("jxl-iff-adapter-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let png_path = root.join("input.png");
        let iff_path = root.join("source.iff");
        {
            let mut writer = png::Encoder::new(File::create(&png_path).unwrap(), 1, 1);
            writer.set_color(png::ColorType::Rgba);
            writer.set_depth(png::BitDepth::Sixteen);
            writer
                .write_header()
                .unwrap()
                .write_image_data(&[0x12, 0x34, 0x34, 0x56, 0x56, 0x78, 0xab, 0xcd])
                .unwrap();
        }
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (oiio, encoder, decoder, inspector) = (
            bin.join("oiiotool.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        crate::process_runner::run_tool(
            &oiio,
            &[
                "--no-autopremult".into(),
                png_path.as_os_str().into(),
                "-d".into(),
                "uint16".into(),
                "--compression".into(),
                "none".into(),
                "-o".into(),
                iff_path.as_os_str().into(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(20),
        )
        .unwrap();
        let original = fs::read(&iff_path).unwrap();
        let catalog = DropState::default();
        let intake = crate::drop_intake::build_result(
            crate::catalog::discover(&[iff_path.clone()], &[]),
            &catalog,
        )
        .unwrap();
        let value = serde_json::to_value(intake).unwrap();
        let id = value["files"][0]["id"].as_str().unwrap();
        let settings: EncoderSettings = serde_json::from_value(
            serde_json::to_value(crate::settings::Settings::defaults("", 4)).unwrap(),
        )
        .unwrap();
        let tools = || Tools {
            encoder: &encoder,
            decoder: &decoder,
            inspector: &inspector,
        };
        assert_eq!(
            inspect(
                &catalog,
                id,
                &root,
                tools(),
                &settings,
                None,
                &AtomicBool::new(false),
                Duration::from_secs(30)
            )
            .err()
            .unwrap()
            .kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(inspect(
            &catalog,
            &uuid::Uuid::new_v4().to_string(),
            &root,
            tools(),
            &settings,
            Some(AlphaAssociation::Straight),
            &AtomicBool::new(false),
            Duration::from_secs(30)
        )
        .is_err());
        let previews = inspect(
            &catalog,
            id,
            &root,
            tools(),
            &settings,
            Some(AlphaAssociation::Premultiplied),
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(previews.len(), 3);
        let json = serde_json::to_value(previews).unwrap();
        assert!(json[0]["previewNote"]
            .as_str()
            .unwrap()
            .contains("conversion is not supported"));
        assert_eq!(json[0]["iffAlpha"], "premultiplied");
        assert!(json[0]["sourceIdentity"]["sha256"].is_string());
        let expected = SourceSnapshot::capture(&iff_path, &AtomicBool::new(false))
            .unwrap()
            .identity;
        assert_eq!(
            json[0]["sourceIdentity"],
            serde_json::to_value(expected).unwrap()
        );
        let straight = inspect(
            &catalog,
            id,
            &root,
            tools(),
            &settings,
            Some(AlphaAssociation::Straight),
            &AtomicBool::new(false),
            Duration::from_secs(30),
        )
        .unwrap();
        let straight = serde_json::to_value(straight).unwrap();
        assert_eq!(straight.as_array().unwrap().len(), 3);
        assert!(straight
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["iffAlpha"] == "straight"));
        assert!(inspect(
            &catalog,
            id,
            &root,
            tools(),
            &settings,
            Some(AlphaAssociation::Straight),
            &AtomicBool::new(true),
            Duration::from_secs(30)
        )
        .is_err());
        assert_eq!(fs::read(&iff_path).unwrap(), original);
        fs::remove_dir_all(root).unwrap();
    }
}
