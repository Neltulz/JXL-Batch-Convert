//! Bounded, read-only source details for files granted through native intake.
//! These observations never authorize conversion or original-file actions.
use crate::{
    drop_intake::DropState,
    exr_inspection::{self, ExrError},
    jpeg_metadata, png_metadata,
    source_identity::SourceSnapshot,
};
use serde::Serialize;
use std::{
    io::Read,
    path::Path,
    sync::{atomic::AtomicBool, Arc, OnceLock},
    time::Duration,
};
use tauri::{State, WebviewWindow};
use tokio::sync::Semaphore;

const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_HEADER_BYTES: u64 = 4 * 1024 * 1024;
static WORKERS: OnceLock<Arc<Semaphore>> = OnceLock::new();

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImageMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bit_depth: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alpha_channel: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    has_icc: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hdr: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDetails {
    metadata: ImageMetadata,
    #[serde(skip_serializing_if = "Option::is_none")]
    review_issue: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata_error: Option<&'static str>,
}

fn unavailable(message: &'static str) -> FileDetails {
    FileDetails {
        metadata: ImageMetadata::default(),
        review_issue: None,
        metadata_error: Some(message),
    }
}

#[cfg(windows)]
fn inspect(path: &Path) -> FileDetails {
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "exr" | "iff") {
        return unavailable("Metadata inspection is not supported for this format yet.");
    }
    let cancel = AtomicBool::new(false);
    let result = (|| -> Result<FileDetails, ()> {
        crate::input_validation::check_path_components(path).map_err(|_| ())?;
        if std::fs::metadata(path).map_err(|_| ())?.len() > MAX_SOURCE_BYTES {
            return Err(());
        }
        let snapshot = SourceSnapshot::capture(path, &cancel).map_err(|_| ())?;
        let pin = snapshot.pin_read_only(&cancel).map_err(|_| ())?;
        let details = match extension.as_str() {
            "jpg" | "jpeg" | "jpe" | "jfif" => match std::fs::File::open(path).and_then(jpeg_metadata::inspect) {
                Ok(info) => FileDetails {
                    metadata: ImageMetadata {
                        width: Some(info.width.into()),
                        height: Some(info.height.into()),
                        bit_depth: Some(info.depth),
                        channels: Some(info.channels),
                        alpha_channel: Some("none"),
                        ..Default::default()
                    },
                    review_issue: None,
                    metadata_error: None,
                },
                Err(_) => unavailable("This JPEG layout is not supported by metadata inspection."),
            },
            "png" => {
                let result = (|| -> Result<ImageMetadata, ()> {
                    let properties = png_metadata::inspect(path, &cancel).map_err(|_| ())?;
                    let file = std::fs::File::open(path).map_err(|_| ())?;
                    let decoder = png::Decoder::new_with_limits(
                        file,
                        png::Limits {
                            bytes: 4 * 1024 * 1024,
                        },
                    );
                    let reader = decoder.read_info().map_err(|_| ())?;
                    let info = reader.info();
                    if info.width == 0 || info.height == 0 {
                        return Err(());
                    }
                    let channels = match info.color_type {
                        png::ColorType::Grayscale => 1,
                        png::ColorType::Rgb => 3,
                        png::ColorType::Indexed => 1,
                        png::ColorType::GrayscaleAlpha => 2,
                        png::ColorType::Rgba => 4,
                    };
                    let alpha = matches!(
                        info.color_type,
                        png::ColorType::GrayscaleAlpha | png::ColorType::Rgba
                    ) || info.trns.is_some();
                    Ok(ImageMetadata {
                        width: Some(info.width),
                        height: Some(info.height),
                        bit_depth: Some(properties.depth),
                        channels: Some(channels),
                        alpha_channel: Some(if alpha { "present" } else { "none" }),
                        has_icc: Some(properties.has_icc),
                        hdr: match properties.transfer {
                            Some(16) => Some("PQ"),
                            Some(18) => Some("HLG"),
                            _ => None,
                        },
                    })
                })();
                match result {
                    Ok(metadata) => FileDetails {
                        metadata,
                        review_issue: None,
                        metadata_error: None,
                    },
                    Err(_) => {
                        unavailable("This PNG layout is not supported by metadata inspection.")
                    }
                }
            }
            "exr" => {
                let mut data = Vec::new();
                std::fs::File::open(path)
                    .map_err(|_| ())?
                    .take(MAX_HEADER_BYTES)
                    .read_to_end(&mut data)
                    .map_err(|_| ())?;
                match exr_inspection::inspect_header(&data, None, None) {
                    Ok(info) => FileDetails {
                        metadata: ImageMetadata {
                            width: Some(info.width),
                            height: Some(info.height),
                            channels: Some(if info.single_channel {
                                1
                            } else if info.alpha {
                                4
                            } else {
                                3
                            }),
                            alpha_channel: Some(if info.alpha { "present" } else { "none" }),
                            ..Default::default()
                        },
                        review_issue: None,
                        metadata_error: None,
                    },
                    Err(ExrError::NeedsColor) => FileDetails {
                        metadata: ImageMetadata::default(),
                        review_issue: Some("exr-missing-color"),
                        metadata_error: None,
                    },
                    Err(ExrError::NeedsChannels) => FileDetails {
                        metadata: ImageMetadata::default(),
                        review_issue: Some("exr-channels"),
                        metadata_error: None,
                    },
                    Err(_) => {
                        unavailable("This EXR layout is not supported by metadata inspection.")
                    }
                }
            }
            _ => FileDetails {
                metadata: ImageMetadata::default(),
                review_issue: Some("iff-unknown-color"),
                metadata_error: Some("IFF metadata inspection is not available yet."),
            },
        };
        pin.assert_unchanged(&cancel).map_err(|_| ())?;
        Ok(details)
    })();
    result.unwrap_or_else(|_| unavailable("Image details are unavailable or the source changed."))
}

#[cfg(not(windows))]
fn inspect(_path: &Path) -> FileDetails {
    unavailable("Metadata inspection is unavailable on this platform.")
}

#[tauri::command]
pub async fn file_details(
    file_id: String,
    window: WebviewWindow,
    catalog: State<'_, DropState>,
) -> Result<FileDetails, String> {
    if window.label() != "main" {
        return Err("Untrusted window.".into());
    }
    if uuid::Uuid::parse_str(&file_id).is_err() {
        return Err("Invalid file identifier.".into());
    }
    let permit = WORKERS
        .get_or_init(|| Arc::new(Semaphore::new(2)))
        .clone()
        .try_acquire_owned()
        .map_err(|_| "Metadata inspection is busy; please retry.".to_owned())?;
    #[cfg(windows)]
    let (path, catalog_read) = catalog.begin_catalog_read(&file_id)?;
    #[cfg(not(windows))]
    let path = catalog.resolve_id(&file_id)?;
    let task = tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        #[cfg(windows)]
        let _catalog_read = catalog_read;
        inspect(&path)
    });
    tokio::time::timeout(Duration::from_secs(15), task)
        .await
        .map_err(|_| "Metadata inspection timed out.".to_owned())?
        .map_err(|_| "Metadata inspection failed.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn real_png_and_progressive_jpeg_report_metadata_without_inventing_color() {
        let root = std::env::temp_dir().join(format!("jxl-details-real-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let png_path = root.join("image.png");
        {
            let file = std::fs::File::create(&png_path).unwrap();
            let mut encoder = png::Encoder::new(file, 3, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Sixteen);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[0; 3 * 2 * 4 * 2]).unwrap();
        }
        let before = std::fs::read(&png_path).unwrap();
        let png = serde_json::to_value(inspect(&png_path)).unwrap();
        assert_eq!(png["metadata"]["width"], 3);
        assert_eq!(png["metadata"]["bitDepth"], 16);
        assert_eq!(png["metadata"]["alphaChannel"], "present");
        assert!(png["metadata"].get("colorSpace").is_none());
        assert_eq!(std::fs::read(&png_path).unwrap(), before);
        let magick = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/imagemagick/magick.exe");
        assert!(
            magick.is_file(),
            "bundled ImageMagick required for JPEG fixture"
        );
        let jpg_path = root.join("progressive.jpg");
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "7x5".into(),
                "xc:red".into(),
                "-interlace".into(),
                "plane".into(),
                jpg_path.as_os_str().to_owned(),
            ],
            &AtomicBool::new(false),
            Duration::from_secs(10),
        )
        .unwrap();
        let before = std::fs::read(&jpg_path).unwrap();
        let jpeg = serde_json::to_value(inspect(&jpg_path)).unwrap();
        assert_eq!(jpeg["metadata"]["width"], 7);
        assert_eq!(jpeg["metadata"]["height"], 5);
        assert_eq!(jpeg["metadata"]["bitDepth"], 8);
        assert!(jpeg["metadata"].get("colorSpace").is_none());
        assert_eq!(std::fs::read(&jpg_path).unwrap(), before);
        std::fs::remove_file(png_path).unwrap();
        std::fs::remove_file(jpg_path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn baseline_jpeg_reports_only_evidenced_properties() {
        fn segment(out: &mut Vec<u8>, marker: u8, data: &[u8]) {
            out.extend([0xff, marker]);
            out.extend(((data.len() + 2) as u16).to_be_bytes());
            out.extend(data);
        }
        let mut bytes = vec![0xff, 0xd8];
        segment(&mut bytes, 0xe0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        segment(&mut bytes, 0xdb, &[0; 65]);
        segment(&mut bytes, 0xc4, &[0; 17]);
        segment(
            &mut bytes,
            0xc0,
            &[8, 0, 2, 0, 3, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0],
        );
        segment(&mut bytes, 0xda, &[3, 1, 0, 2, 0, 3, 0, 0, 63, 0]);
        bytes.extend([0x31, 0xff, 0x00, 0x22, 0xff, 0xd9]);
        let root = std::env::temp_dir().join(format!("jxl-details-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let file = root.join("fixture.jpg");
        std::fs::write(&file, &bytes).unwrap();
        let json = serde_json::to_value(inspect(&file)).unwrap();
        assert_eq!(
            json["metadata"],
            serde_json::json!({"width":3,"height":2,"bitDepth":8,"channels":3,"alphaChannel":"none"})
        );
        assert!(json.get("metadataError").is_none());
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    fn unsupported_formats_are_explicit_and_have_no_guessed_metadata() {
        let json = serde_json::to_value(inspect(Path::new("unknown.xyz"))).unwrap();
        assert_eq!(json["metadata"], serde_json::json!({}));
        assert!(json["metadataError"].is_string());
    }
    #[test]
    fn invalid_jpeg_is_reported_without_guessed_properties() {
        let root = std::env::temp_dir().join(format!("jxl-details-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let file = root.join("invalid.jpg");
        std::fs::write(&file, b"not a jpeg").unwrap();
        let json = serde_json::to_value(inspect(&file)).unwrap();
        assert_eq!(json["metadata"], serde_json::json!({}));
        assert!(json["metadataError"].is_string());
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
