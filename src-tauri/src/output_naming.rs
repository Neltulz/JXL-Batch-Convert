//! Pure output naming. This does not inspect existing files, reserve destinations,
//! follow filesystem aliases, or authorize replacement of an existing file.
//! Callers must run a separate, identity-aware output planning step before writing.

use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputMode {
    Original,
    Subfolder,
    Specific,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorChoice {
    Metadata,
    Srgb,
    LinearSrgb,
    AcesCg,
    LinearRec2020,
    LinearP3,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hdr {
    Pq,
    Hlg,
    ScRgb,
}
#[derive(Default, Clone, Copy, Debug)]
pub struct ImageProperties {
    pub bit_depth: Option<u8>,
    pub hdr: Option<Hdr>,
}
#[derive(Default, Clone, Copy, Debug)]
pub struct EncodingOverrides {
    pub distance: Option<f64>,
    pub effort: Option<u8>,
    /// None inherits; Some(None) explicitly selects automatic precision.
    pub output_bit_depth: Option<Option<u8>>,
}

pub struct Source<'a> {
    pub path: &'a Path,
    pub name: &'a str,
    pub directory: &'a Path,
    pub relative_directory: &'a Path,
    pub color_choice: Option<ColorChoice>,
    pub overrides: EncodingOverrides,
}

pub struct NamingSettings<'a> {
    pub output_mode: OutputMode,
    pub output_dir: &'a Path,
    pub subfolder: &'a str,
    pub prefix: &'a str,
    pub suffix: &'a str,
    pub append_names: bool,
    pub filename_hdr: bool,
    pub filename_mode: bool,
    pub filename_bit_depth: bool,
    pub filename_color: bool,
    pub filename_progressive: bool,
    pub filename_noise: bool,
    pub strip_filename_brackets: bool,
    /// None means auto precision.
    pub output_bit_depth: Option<u8>,
    pub distance: f64,
    pub effort: u8,
    pub force_vardct: bool,
    pub progressive: bool,
    pub preserves_transparency: bool,
    pub noise: bool,
    pub noise_iso: f64,
    pub modular: bool,
    pub iff_color: Option<ColorChoice>,
}

fn number(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    if n.abs() < 0.000001 {
        return format!("{n:e}");
    }
    n.to_string()
}



/// Remove complete bracketed sections, leaving unmatched brackets untouched.
fn strip_bracketed(stem: &str) -> String {
    let mut result = String::new();
    let mut remaining = stem;
    while let Some(start) = remaining.find('[') {
        let Some(end) = remaining[start + 1..].find(']') else { break; };
        result.push_str(&remaining[..start]);
        remaining = &remaining[start + 1 + end + 1..];
    }
    result.push_str(remaining);
    result.trim().to_owned()
}

fn valid_windows_name(name: &str) -> bool {
    if name.is_empty()
        || name.encode_utf16().count() > 255
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c <= '\u{1f}' || "<>:\"/\\|?*".contains(c))
    {
        return false;
    }
    let root = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    if matches!(root.as_str(), "con" | "prn" | "aux" | "nul") {
        return false;
    }
    if root.len() == 4
        && (root.starts_with("com") || root.starts_with("lpt"))
        && matches!(root.as_bytes()[3], b'1'..=b'9')
    {
        return false;
    }
    true
}

fn safe_relative(path: &Path) -> bool {
    path.components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

/// Construct the requested destination name from already validated settings.
/// Per-source settings override the global encoding values and IFF color choice.
pub fn output_path(
    source: &Source<'_>,
    settings: &NamingSettings<'_>,
    properties: ImageProperties,
) -> Result<PathBuf, &'static str> {
    let distance = source.overrides.distance.unwrap_or(settings.distance);
    let effort = source.overrides.effort.unwrap_or(settings.effort);
    let depth = source
        .overrides
        .output_bit_depth
        .unwrap_or(settings.output_bit_depth);
    if !distance.is_finite()
        || !(0.0..=25.0).contains(&distance)
        || !(1..=11).contains(&effort)
        || !settings.noise_iso.is_finite()
    {
        return Err("Invalid encoding settings.");
    }
    if depth.is_some_and(|bits| !matches!(bits, 8 | 10 | 12 | 16)) {
        return Err("Invalid output bit depth.");
    }
    if !safe_relative(source.relative_directory) {
        return Err("Invalid relative output directory.");
    }
    let directory = match settings.output_mode {
        OutputMode::Original => source.directory.to_path_buf(),
        OutputMode::Subfolder => {
            if !valid_windows_name(settings.subfolder)
                || settings.subfolder.encode_utf16().count() > 100
            {
                return Err("Invalid output subfolder.");
            }
            source.directory.join(settings.subfolder)
        }
        OutputMode::Specific => {
            if !settings.output_dir.is_absolute() {
                return Err("Choose an absolute output directory.");
            }
            settings.output_dir.join(source.relative_directory)
        }
    };
    let extension = source
        .path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let color = match source.color_choice {
        None => settings.iff_color,
        Some(choice)
            if extension == "iff"
                && matches!(
                    choice,
                    ColorChoice::Metadata
                        | ColorChoice::Srgb
                        | ColorChoice::LinearSrgb
                        | ColorChoice::AcesCg
                ) =>
        {
            Some(choice)
        }
        Some(choice) if extension == "exr" && choice != ColorChoice::Srgb => None,
        Some(_) => {
            return Err("This source format does not support the selected color interpretation.")
        }
    };
    let iff_label = if extension == "iff" {
        match color {
            Some(ColorChoice::Srgb) => Some("sRGB"),
            Some(ColorChoice::LinearSrgb) => Some("LsRGB"),
            Some(ColorChoice::AcesCg) => Some("ACEScg"),
            _ => None,
        }
    } else {
        None
    };
    let mut property_parts = Vec::new();
    if let Some(hdr) = properties.hdr.filter(|_| settings.append_names && settings.filename_hdr) {
        property_parts.push(format!(
            "HDR-{}",
            match hdr {
                Hdr::Pq => "PQ",
                Hdr::Hlg => "HLG",
                Hdr::ScRgb => "scRGB",
            }
        ));
    }
    if let Some(bits @ 10..=64) = properties.bit_depth.filter(|_| settings.append_names && settings.filename_bit_depth) {
        property_parts.push(format!("src-{bits}bit"));
    }
    let properties_tag = if property_parts.is_empty() {
        String::new()
    } else {
        format!(" [{}]", property_parts.join(" "))
    };
    let tag = if settings.append_names {
        if matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif")
            && !settings.force_vardct
            && depth.is_none()
        {
            format!(" [JPEG transcode e{effort}]")
        } else {
            let output_depth = depth.or_else(|| match extension.as_str() {
                "avif" => Some(16),
                "png" | "tif" | "tiff" | "jpg" | "jpeg" | "jpe" | "jfif" | "tga" | "icb" | "vda" | "vst" | "bmp" | "gif" => properties.bit_depth,
                _ => None,
            });
            let reduces_precision = properties.bit_depth.zip(depth)
                .is_some_and(|(source_bits, output_bits)| output_bits < source_bits)
                || (extension == "jxl" && properties.bit_depth.is_none() && depth.is_some());
            let may_change_alpha = matches!(extension.as_str(), "png" | "jxl") && !settings.preserves_transparency;
            let label = if distance == 0.0 && !reduces_precision && !may_change_alpha { "pixel lossless " } else { "" };
            let mut tag = format!(" [{label}d{} e{effort}", number(distance).replace('.', "-"));
            if settings.filename_mode {
                tag.push_str(if distance == 0.0 || settings.modular { " modular" } else { " VarDCT" });
            }
            if let Some(bits) = output_depth.filter(|_| settings.filename_bit_depth) {
                tag.push_str(&format!(" out-{bits}bit"));
            }
            if settings.progressive && settings.filename_progressive {
                tag.push_str(" prog");
            }
            if settings.noise && settings.filename_noise && distance > 0.0 && !settings.modular {
                tag.push_str(&format!(" noise{}", number(settings.noise_iso)));
            }
            if let Some(label) = iff_label.filter(|_| settings.filename_color) {
                tag.push_str(&format!(" {label}"));
            }
            tag.push(']');
            tag
        }
    } else {
        String::new()
    };
    let stem = Path::new(source.name)
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("Invalid input filename.")?;
    let cleaned;
    let stem = if settings.strip_filename_brackets {
        cleaned = strip_bracketed(stem);
        if cleaned.is_empty() { return Err("Removing bracketed text leaves an empty filename."); }
        cleaned.as_str()
    } else { stem };
    let name = format!(
        "{}{stem}{properties_tag}{}{tag}.jxl",
        settings.prefix, settings.suffix
    );
    if !valid_windows_name(&name) {
        return Err("The output filename is not a valid Windows filename.");
    }
    Ok(directory.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source<'a>(name: &'a str) -> Source<'a> {
        Source {
            path: Path::new(name),
            name,
            directory: Path::new("."),
            relative_directory: Path::new(""),
            color_choice: None,
            overrides: EncodingOverrides::default(),
        }
    }
    fn settings() -> NamingSettings<'static> {
        NamingSettings {
            output_mode: OutputMode::Original,
            output_dir: Path::new(""),
            subfolder: "_JXLBC_Output",
            prefix: "",
            suffix: "",
            append_names: true,
            filename_hdr: true, filename_mode: true, filename_bit_depth: true,
            filename_color: true, filename_progressive: true, filename_noise: true,
            strip_filename_brackets: true,
            output_bit_depth: None,
            distance: 1.0,
            effort: 7,
            force_vardct: true,
            progressive: false,
            preserves_transparency: true,
            noise: false,
            noise_iso: 10.0,
            modular: false,
            iff_color: None,
        }
    }
    fn name(path: PathBuf) -> String {
        path.file_name().unwrap().to_string_lossy().into_owned()
    }
    #[test]
    fn source_precision_is_independent_of_output_precision() {
        let s = settings();
        let p = ImageProperties {
            bit_depth: Some(10),
            hdr: Some(Hdr::Pq),
        };
        assert_eq!(
            name(output_path(&source("photo.avif"), &s, p).unwrap()),
            "photo [HDR-PQ src-10bit] [d1 e7 VarDCT out-16bit].jxl"
        );
    }
    #[test]
    fn iff_color_is_hidden_when_encoding_suffix_is_disabled() {
        let mut s = settings();
        s.append_names = false;
        let mut f = source("image.IFF");
        f.color_choice = Some(ColorChoice::LinearSrgb);
        assert_eq!(
            name(output_path(&f, &s, ImageProperties::default()).unwrap()),
            "image.jxl"
        );
    }
    #[test]
    fn jpeg_transcode_and_per_file_settings_are_honored() {
        let mut s = settings();
        s.force_vardct = false;
        let mut f = source("image.jpg");
        f.overrides.effort = Some(5);
        assert_eq!(
            name(output_path(&f, &s, ImageProperties::default()).unwrap()),
            "image [JPEG transcode e5].jxl"
        );
        f.overrides.output_bit_depth = Some(Some(16));
        assert_eq!(
            name(output_path(&f, &s, ImageProperties::default()).unwrap()),
            "image [d1 e5 VarDCT out-16bit].jxl"
        );
    }
    #[test]
    fn explicit_auto_override_restores_jpeg_transcoding() {
        let mut s = settings();
        s.output_bit_depth = Some(16);
        s.force_vardct = false;
        let mut f = source("image.jpg");
        f.overrides.output_bit_depth = Some(None);
        assert_eq!(
            name(output_path(&f, &s, ImageProperties::default()).unwrap()),
            "image [JPEG transcode e7].jxl"
        );
    }
    #[test]
    fn invalid_names_and_relative_traversal_are_rejected() {
        let mut s = settings();
        s.prefix = "CON.";
        assert!(output_path(&source("photo.png"), &s, ImageProperties::default()).is_err());
        s.prefix = "";
        let mut f = source("photo.png");
        f.relative_directory = Path::new("../other");
        assert!(output_path(&f, &s, ImageProperties::default()).is_err());
    }
    #[test]
    fn lossless_pixel_names_differ_from_jpeg_transcodes() {
        let mut s = settings();
        s.distance = 0.0;
        s.modular = true;
        assert_eq!(name(output_path(&source("image.png"), &s, ImageProperties::default()).unwrap()),
            "image [pixel lossless d0 e7 modular].jxl");
        s.output_bit_depth = Some(16);
        assert_eq!(name(output_path(&source("image.png"), &s, ImageProperties::default()).unwrap()),
            "image [pixel lossless d0 e7 modular out-16bit].jxl");
        s.output_bit_depth = Some(8);
        assert_eq!(name(output_path(&source("image.png"), &s, ImageProperties { bit_depth: Some(16), hdr: None }).unwrap()),
            "image [src-16bit] [d0 e7 modular out-8bit].jxl");
        s.output_bit_depth = None;
        s.force_vardct = false;
        assert_eq!(name(output_path(&source("photo.jpg"), &s, ImageProperties::default()).unwrap()),
            "photo [JPEG transcode e7].jxl");
        s.append_names = false;
        assert_eq!(name(output_path(&source("image.png"), &s, ImageProperties::default()).unwrap()),
            "image.jxl");
    }
    #[test]
    fn strips_complete_brackets_only_when_enabled() {
        let mut s = settings();
        assert_eq!(name(output_path(&source("wasserfassstelle_original [d0 e7] [sRGB-assumed].png"), &s, ImageProperties::default()).unwrap()), "wasserfassstelle_original [d1 e7 VarDCT].jxl");
        s.strip_filename_brackets = false;
        assert_eq!(name(output_path(&source("image [old].png"), &s, ImageProperties::default()).unwrap()), "image [old] [d1 e7 VarDCT].jxl");
        s.strip_filename_brackets = true;
        assert!(output_path(&source("[only].png"), &s, ImageProperties::default()).is_err());
        assert_eq!(strip_bracketed("name [unfinished"), "name [unfinished");
    }
    #[test]
    fn filename_detail_preferences_only_add_selected_actual_values() {
        let mut s = settings();
        s.progressive = true; s.noise = true; s.noise_iso = 400.0;
        let p = ImageProperties { bit_depth: Some(16), hdr: Some(Hdr::Pq) };
        let full = name(output_path(&source("image.png"), &s, p).unwrap());
        for part in ["HDR-PQ", "src-16bit", "VarDCT", "out-16bit", "prog", "noise400"] { assert!(full.contains(part), "{part}"); }
        s.filename_hdr = false; s.filename_mode = false; s.filename_bit_depth = false;
        s.filename_color = false; s.filename_progressive = false; s.filename_noise = false;
        assert_eq!(name(output_path(&source("image.png"), &s, p).unwrap()), "image [d1 e7].jxl");
        s.filename_color = false;
        let mut iff = source("image.iff"); iff.color_choice = Some(ColorChoice::LinearSrgb);
        assert!(!name(output_path(&iff, &s, ImageProperties::default()).unwrap()).contains("LsRGB"));
    }
    #[test]
    fn noise_is_only_labeled_when_used() {
        let mut s = settings();
        s.noise = true;
        s.noise_iso = 3200.0;
        assert!(
            name(output_path(&source("a.png"), &s, ImageProperties::default()).unwrap())
                .contains("noise3200")
        );
        s.distance = 0.0;
        assert!(
            !name(output_path(&source("a.png"), &s, ImageProperties::default()).unwrap())
                .contains("noise")
        );
    }
}
