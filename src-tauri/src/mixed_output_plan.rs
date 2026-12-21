//! Destination naming and collision selection. PNG precision is read from its bounded header. Publication
//! still requires the identity-bound no-clobber transaction.
use crate::{
    output_naming::{self, EncodingOverrides, ImageProperties, NamingSettings, OutputMode, Source},
    per_file_settings::{Color, EncodingOverride, IffAlpha},
    settings::Settings,
};
use std::{
    collections::HashSet,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

// This is naming evidence only. The independently isolated TIFF decoder later
// validates every tag and checks the same identity before any publication.
pub(crate) fn tiff_source_depth(path: &Path) -> Option<u8> {
    tiff_naming_properties(path).map(|(depth, _)| depth)
}

fn tiff_naming_properties(path: &Path) -> Option<(u8, bool)> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = [0u8; 8];
    f.read_exact(&mut h).ok()?;
    let le = match &h[..4] {
        b"II\x2a\0" => true,
        b"MM\0\x2a" => false,
        _ => return None,
    };
    let u16v = |b: &[u8]| {
        if le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        }
    };
    let u32v = |b: &[u8]| {
        if le {
            u32::from_le_bytes(b.try_into().unwrap())
        } else {
            u32::from_be_bytes(b.try_into().unwrap())
        }
    };
    f.seek(SeekFrom::Start(u32v(&h[4..8]) as u64)).ok()?;
    let mut n = [0; 2];
    f.read_exact(&mut n).ok()?;
    let count = u16v(&n);
    if count > 256 {
        return None;
    }
    let mut bits = None;
    let mut has_icc = false;
    for _ in 0..count {
        let mut e = [0; 12];
        f.read_exact(&mut e).ok()?;
        match u16v(&e[..2]) {
            258 => {
                let samples = u32v(&e[4..8]) as usize;
                if bits.is_some() || u16v(&e[2..4]) != 3 || !(3..=4).contains(&samples) {
                    return None;
                }
                bits = Some((u32v(&e[8..12]), samples));
            }
            34675 => has_icc = true,
            _ => (),
        }
    }
    let (offset, samples) = bits?;
    f.seek(SeekFrom::Start(offset as u64)).ok()?;
    let mut data = [0u8; 8];
    f.read_exact(&mut data[..samples * 2]).ok()?;
    let depth = u16v(&data[..2]);
    if !matches!(depth, 8 | 16) || data[..samples * 2].chunks_exact(2).any(|sample| u16v(sample) != depth) {
        return None;
    }
    Some((depth as u8, has_icc))
}

fn png_source_depth(path: &Path) -> Option<u8> {
    let mut header = [0u8; 25];
    std::fs::File::open(path)
        .ok()?
        .read_exact(&mut header)
        .ok()?;
    if &header[..8] != b"\x89PNG\r\n\x1a\n" || &header[8..16] != b"\0\0\0\rIHDR" {
        return None;
    }
    match header[24] {
        8 => Some(8),
        16 => Some(16),
        _ => None,
    }
}

/// Only classify simple PNGs whose color metadata is absent; full validation
/// and source identity checks are repeated before any publication.
fn png_color_label(path: &Path, assume: bool) -> Option<&'static str> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut signature = [0u8; 8];
    file.read_exact(&mut signature).ok()?;
    if &signature != b"\x89PNG\r\n\x1a\n" { return None; }
    let mut srgb = false;
    for _ in 0..64 {
        let mut header = [0u8; 8];
        file.read_exact(&mut header).ok()?;
        let len = u32::from_be_bytes(header[..4].try_into().ok()?) as u64;
        match &header[4..] {
            b"IDAT" => return if srgb { Some("sRGB") } else if assume { Some("sRGB-asm") } else { None },
            b"sRGB" if len == 1 && !srgb => srgb = true,
            b"IHDR" if len == 13 => (), b"PLTE" if len <= 768 => (),
            b"tRNS" if len <= 256 => (), b"pHYs" if len == 9 => (),
            b"tEXt" | b"zTXt" | b"iTXt" if len <= 64 * 1024 * 1024 => (),
            _ => return None,
        }
        file.seek(SeekFrom::Current(i64::try_from(len + 4).ok()?)).ok()?;
    }
    None
}

fn naming_extension(path: &Path) -> io::Result<String> {
    match crate::image_signature::extension(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound =>
            Ok(path.extension().and_then(|v| v.to_str()).unwrap_or("").to_ascii_lowercase()),
        result => result,
    }
}

pub fn base(
    source: &Path,
    global: &Settings,
    per_file: Option<&EncodingOverride>,
) -> io::Result<PathBuf> {
    base_with_relative(source, global, per_file, Path::new(""))
}
/// relative must come from the authorized source catalog, not renderer input.
pub fn base_with_relative(
    source: &Path,
    global: &Settings,
    per_file: Option<&EncodingOverride>,
    relative: &Path,
) -> io::Result<PathBuf> {
    base_with_review(source, global, per_file, None, None, relative)
}
pub fn base_with_review(
    source: &Path,
    global: &Settings,
    per_file: Option<&EncodingOverride>,
    color: Option<&Color>,
    alpha: Option<&IffAlpha>,
    relative: &Path,
) -> io::Result<PathBuf> {
    base_with_review_and_avif_depth(source, global, per_file, color, alpha, relative, None)
}
pub(crate) fn base_with_review_and_avif_depth(
    source: &Path,
    global: &Settings,
    per_file: Option<&EncodingOverride>,
    color: Option<&Color>,
    alpha: Option<&IffAlpha>,
    relative: &Path,
    avif_depth: Option<u8>,
) -> io::Result<PathBuf> {
    let v = serde_json::to_value(global).map_err(io::Error::other)?;
    let string = |key: &str| {
        v[key]
            .as_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing naming setting"))
    };
    let boolval = |key: &str| {
        v[key]
            .as_bool()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid naming setting"))
    };
    let depth = |value: &serde_json::Value| -> io::Result<Option<u8>> {
        if value.as_str() == Some("auto") {
            Ok(None)
        } else {
            value
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| matches!(n, 8 | 10 | 12 | 16))
                .map(Some)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid output depth"))
        }
    };
    let override_depth = per_file
        .and_then(|o| o.output_bit_depth.as_ref())
        .map(depth)
        .transpose()?;
    let parent = source
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing source parent"))?;
    let name = source
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid source name"))?;
    let mut normalized_relative = PathBuf::new();
    for component in relative.components() {
        match component {
            std::path::Component::Normal(name) => normalized_relative.push(name),
            std::path::Component::CurDir => (),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid relative output directory",
                ))
            }
        }
    }
    let extension = naming_extension(source)?;
    // Used only for format-dependent labels. All reads and output stems use the actual source.
    let format_path = source.with_extension(&extension);
    let mapped_color = match color {
        Some(Color::RequireMetadata) => Some(output_naming::ColorChoice::Metadata),
        Some(Color::Srgb) => Some(output_naming::ColorChoice::Srgb),
        Some(Color::LinearSrgb) => Some(output_naming::ColorChoice::LinearSrgb),
        Some(Color::Acescg) => Some(output_naming::ColorChoice::AcesCg),
        Some(Color::LinearRec2020) => Some(output_naming::ColorChoice::LinearRec2020),
        Some(Color::LinearP3) => Some(output_naming::ColorChoice::LinearP3),
        None => None,
    };
    let straight = extension == "iff" && matches!(alpha, Some(IffAlpha::Straight));
    let src = Source {
        path: &format_path,
        name,
        directory: parent,
        relative_directory: &normalized_relative,
        color_choice: if extension == "iff" {
            mapped_color
        } else {
            None
        },
        overrides: EncodingOverrides {
            distance: per_file.and_then(|o| o.distance),
            effort: per_file.and_then(|o| o.effort),
            output_bit_depth: if straight {
                Some(Some(16))
            } else if matches!(extension.as_str(), "tga" | "icb" | "vda" | "vst" | "bmp" | "gif")
                && override_depth.is_none()
                && v["outputBitDepth"] == "auto"
            {
                Some(Some(8))
            } else {
                override_depth
            },
        },
    };
    let mode = match string("outputMode")? {
        "original" => OutputMode::Original,
        "subfolder" => OutputMode::Subfolder,
        "specific" => OutputMode::Specific,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Unsupported output folder mode",
            ))
        }
    };
    let settings = NamingSettings {
        output_mode: mode,
        output_dir: Path::new(string("outputDir")?),
        subfolder: string("subfolder")?,
        prefix: string("outputPrefix")?,
        suffix: string("outputSuffix")?,
        append_names: boolval("appendNames")?,
        filename_hdr: boolval("filenameHdr")?,
        filename_mode: boolval("filenameMode")?,
        filename_bit_depth: boolval("filenameBitDepth")?,
        filename_color: boolval("filenameColor")?,
        filename_progressive: boolval("filenameProgressive")?,
        filename_noise: boolval("filenameNoise")?,
        strip_filename_brackets: boolval("stripFilenameBrackets")?,
        output_bit_depth: depth(&v["outputBitDepth"])?,
        distance: v["distance"]
            .as_f64()
            .ok_or_else(|| io::Error::other("Invalid distance"))?,
        effort: v["effort"]
            .as_u64()
            .and_then(|v| u8::try_from(v).ok())
            .ok_or_else(|| io::Error::other("Invalid effort"))?,
        force_vardct: boolval("forceVardct")?,
        progressive: boolval("progressive")?,
        preserves_transparency: boolval("keepInvisible")? && v["alphaDistance"].as_f64() == Some(0.0),
        noise: boolval("noise")?,
        noise_iso: v["noiseIso"]
            .as_f64()
            .ok_or_else(|| io::Error::other("Invalid noise"))?,
        modular: string("mathMode")? == "modular",
        iff_color: if extension == "iff" {
            match string("iffColor")? {
                "srgb" => Some(output_naming::ColorChoice::Srgb),
                "linear-srgb" => Some(output_naming::ColorChoice::LinearSrgb),
                "acescg" => Some(output_naming::ColorChoice::AcesCg),
                _ => None,
            }
        } else {
            None
        },
    };
    let mut output = output_naming::output_path(
        &src,
        &settings,
        ImageProperties {
            bit_depth: if straight {
                Some(16)
            } else if extension == "exr" {
                None
            } else if crate::still_format::coder(&extension).is_some() {
                None // Decoder determines precision after output planning.
            } else if extension == "png" {
                png_source_depth(source)
            } else if extension == "avif" {
                avif_depth.or(Some(8))
            } else if matches!(extension.as_str(), "tif" | "tiff") {
                tiff_source_depth(source)
            } else {
                Some(8)
            },
            hdr: None,
        },
    )
    .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut labels = Vec::new();
    // Source inspection here affects the filename only; conversion independently
    // validates the source and protects its identity before publication.
    #[cfg(windows)]
    if settings.append_names {
        let animated = match extension.as_str() {
            "gif" => crate::gif_metadata::inspect(source).ok().map(|info| info.frames > 1),
            "webp" => crate::animation_metadata::webp(source).ok().map(|info| info.animated),
            _ => None,
        };
        if animated == Some(true) { labels.push("anim"); }
    }
    if settings.append_names && settings.filename_color && extension == "png" {
        if let Some(label) = png_color_label(source, v["assumeUntaggedSrgb"] == true) {
            labels.push(label);
        }
    }
    if settings.append_names && settings.filename_color && matches!(extension.as_str(), "tga" | "icb" | "vda" | "vst" | "bmp" | "gif") && v["assumeUntaggedSrgb"] == true {
        labels.push("sRGB-asm");
    }
    if settings.append_names && settings.filename_color && matches!(extension.as_str(), "tif" | "tiff") {
        match tiff_naming_properties(source) {
            Some((_, true)) => labels.push("ICC"),
            Some((_, false)) if v["assumeUntaggedSrgb"] == true => labels.push("sRGB-asm"),
            _ => (),
        }
    }
    if settings.append_names && settings.filename_color && extension == "exr"
        && (matches!(color, Some(Color::LinearSrgb))
            || color.is_none() && v["exrAssumeSrgb"] == true)
    {
        labels.push("LsRGB");
    }
    if settings.append_names && settings.filename_color
        && matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif")
        && settings.force_vardct && v["assumeUntaggedSrgb"] == true {
        // Tagged JPEGs are either verified as sRGB or color-managed to sRGB;
        // the assumption label is appropriate only when no ICC is present.
        labels.push(if matches!(crate::jpeg_icc::assemble(source), Ok(Some(_))) {
            "sRGB"
        } else {
            "sRGB-asm"
        });
    }
    if straight {
        labels.push("alpha-straight");
    }
    if !labels.is_empty() {
        let stem = output
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| io::Error::other("Invalid output name"))?;
        let name = format!("{stem} [{}].jxl", labels.join(" "));
        if name.encode_utf16().count() > 255 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Output filename is too long",
            ));
        }
        output.set_file_name(name);
    }
    Ok(output)
}
/// Plan the independently encoded pixel-lossless candidate.
pub(crate) fn pixel_lossless_base(source: &Path, global: &Settings, per_file: Option<&EncodingOverride>, relative: &Path,
    color: Option<&Color>, avif_depth: Option<u8>) -> io::Result<PathBuf> {
    let mut value = serde_json::to_value(global).map_err(io::Error::other)?;
    value["distance"] = 0.into(); value["mathMode"] = "modular".into(); value["noise"] = false.into();
    value["outputBitDepth"] = "auto".into();
    value["alphaDistance"] = 0.into();
    value["keepInvisible"] = true.into();
    let extension = naming_extension(source)?;
    if matches!(extension.as_str(), "jpg" | "jpeg" | "jpe" | "jfif") {
        value["forceVardct"] = true.into();
    }
    // These specialized pipelines verify a fixed effort-4 lossless encoding.
    let fixed_effort = matches!(extension.as_str(), "exr" | "avif");
    if fixed_effort { value["effort"] = 4.into(); }
    if !matches!(extension.as_str(), "png" | "jxl" | "jpg" | "jpeg" | "jpe" | "jfif")
        && value["outputMode"] == "original" && value["existingAction"] != "rename-new"
        && value["appendNames"] == false && value["outputPrefix"] == "" && value["outputSuffix"] == "" {
        return Ok(source.with_extension("jxl"));
    }
    let actual = Settings::parse(value).map_err(io::Error::other)?;
    let mut override_value = per_file.cloned();
    if let Some(override_value) = override_value.as_mut() {
        override_value.distance = Some(0.0);
        if fixed_effort { override_value.effort = None; }
        override_value.output_bit_depth = None;
    }
    base_with_review_and_avif_depth(source, &actual, override_value.as_ref(), color, None, relative, avif_depth)
}

/// Build the filename for the actual cjxl lossless-JPEG transcode settings.
/// The encoder path uses its default effort 7, independent of pixel settings.
pub(crate) fn jpeg_fallback_base(
    source: &Path,
    global: &Settings,
    relative: &Path,
) -> io::Result<PathBuf> {
    jpeg_transcode_base(source, global, relative, true)
}

pub(crate) fn jpeg_transcode_base(
    source: &Path,
    global: &Settings,
    relative: &Path,
    fallback: bool,
) -> io::Result<PathBuf> {
    let mut value = serde_json::to_value(global).map_err(io::Error::other)?;
    value["forceVardct"] = false.into();
    value["mathMode"] = "modular".into();
    value["outputBitDepth"] = "auto".into();
    value["distance"] = 0.into();
    value["effort"] = 7.into();
    if fallback {
        value["appendNames"] = true.into();
    } else {
        value["progressive"] = false.into();
    }
    value["noise"] = false.into();
    let actual = Settings::parse(value).map_err(io::Error::other)?;
    base_with_relative(source, &actual, None, relative)
}

fn numbered(base: &Path, index: usize) -> io::Result<PathBuf> {
    if index == 0 {
        return Ok(base.to_owned());
    }
    let stem = base
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| io::Error::other("Invalid filename"))?;
    Ok(base.with_file_name(format!("{stem} ({index}).jxl")))
}
fn key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}
pub fn choose(
    base: &Path,
    rename_new: bool,
    reserved: &mut HashSet<String>,
) -> io::Result<PathBuf> {
    for n in 0..=10_000 {
        let path = numbered(base, n)?;
        let used = reserved.contains(&key(&path));
        if !used && (!rename_new || !path.try_exists()?) {
            reserved.insert(key(&path));
            return Ok(path);
        }
        if !rename_new {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Duplicate planned output",
            ));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "No available output name",
    ))
}
/// Choose a later candidate without touching any existing file. Publication
/// must still use a no-replace rename because this check can race.
pub(crate) fn next_available(base: &Path, current: &Path) -> io::Result<PathBuf> {
    if !valid_choice(base, current, true) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid planned output",
        ));
    }
    let mut reached = false;
    for index in 0..=10_000 {
        let candidate = numbered(base, index)?;
        if reached && !candidate.try_exists()? {
            return Ok(candidate);
        }
        if candidate == current {
            reached = true;
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "No available output name",
    ))
}
pub fn valid_choice(base: &Path, candidate: &Path, rename_new: bool) -> bool {
    if base == candidate {
        return true;
    }
    if !rename_new || base.parent() != candidate.parent() {
        return false;
    }
    let Some(stem) = base.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let Some(name) = candidate.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let prefix = format!("{stem} (");
    let Some(number) = name
        .strip_prefix(&prefix)
        .and_then(|s| s.strip_suffix(").jxl"))
    else {
        return false;
    };
    number
        .parse::<usize>()
        .ok()
        .is_some_and(|n| (1..=10_000).contains(&n) && n.to_string() == number)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preflight_tagged_jpeg_and_empty_stem_match_admission() {
        let root = std::env::temp_dir();
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        value["forceVardct"] = false.into();
        value["outputBitDepth"] = "auto".into();
        value["effort"] = 7.into();
        value["appendNames"] = true.into();
        value["stripFilenameBrackets"] = true.into();
        let settings = Settings::parse(value.clone()).unwrap();
        value["forceVardct"] = true.into();
        value["distance"] = 1.into();
        value["mathMode"] = "vardct".into();
        let pixel = Settings::parse(value).unwrap();
        assert_eq!(
            base(&root.join("photo.jpg"), &pixel, None).unwrap().file_name().unwrap(),
            "photo [d1 e7 VD 8b] [sRGB-asm].jxl"
        );
        let mut reserved = HashSet::new();
        let jpg = base(&root.join("photo.jpg"), &settings, None).unwrap();
        let jpeg = base(&root.join("photo.jpeg"), &settings, None).unwrap();
        assert_eq!(jpg.file_name().unwrap(), "photo [JPEG transcode e7].jxl");
        assert_eq!(jpg, jpeg);
        choose(&jpg, false, &mut reserved).unwrap();
        assert_eq!(choose(&jpeg, false, &mut reserved).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert!(base(&root.join("[photo].png"), &settings, None).unwrap_err()
            .to_string().contains("empty filename"));
    }

    #[test]
    fn fallback_name_uses_actual_transcode_settings() {
        let root = std::env::temp_dir().join("jxl-fallback-name");
        let source = root.join("photo.jpg");
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        value["outputMode"] = "original".into();
        value["distance"] = 1.5.into();
        value["effort"] = 5.into();
        value["appendNames"] = false.into();
        let settings = Settings::parse(value).unwrap();
        let out = jpeg_fallback_base(&source, &settings, Path::new("")).unwrap();
        assert_eq!(
            out.file_name().unwrap().to_str().unwrap(),
            "photo [JPEG transcode e7].jxl"
        );
    }
    #[test]
    fn specific_root_preserves_only_safe_relative_folders() {
        let root = std::env::temp_dir();
        let source = root.join("source.png");
        let output = root.join("selected");
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        value["outputMode"] = serde_json::json!("specific");
        value["outputDir"] = serde_json::json!(output);
        value["appendNames"] = serde_json::json!(false);
        let settings = Settings::parse(value).unwrap();
        assert_eq!(
            base_with_relative(&source, &settings, None, Path::new("nested")).unwrap(),
            output.join("nested/source.jxl")
        );
        assert!(base_with_relative(&source, &settings, None, Path::new("../escape")).is_err());
        assert!(base_with_relative(&source, &settings, None, &root).is_err());
    }
    #[test]
    fn numbering_rejects_other_paths_and_reserves_unique_names() {
        let root = std::env::temp_dir();
        let base = root.join("photo.jxl");
        let mut used = HashSet::new();
        used.insert(key(&base));
        let chosen = choose(&base, true, &mut used).unwrap();
        assert_eq!(chosen.file_name().unwrap(), "photo (1).jxl");
        assert!(valid_choice(&base, &chosen, true));
        assert!(!valid_choice(&base, &root.join("else.jxl"), true));
        assert!(!valid_choice(&base, &chosen, false));
    }
}
