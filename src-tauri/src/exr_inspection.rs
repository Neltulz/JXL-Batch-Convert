//! Fail-closed header-only OpenEXR inspection. This does not decode samples,
//! inspect source identity, or authorize a conversion or original-file action.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExrError {
    Invalid(&'static str),
    NeedsChannels,
    NeedsColor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinearColor {
    Srgb,
    AcesCg,
    Rec2020,
    P3D65,
}
impl LinearColor {
    fn chromaticities(self) -> [f32; 8] {
        match self {
            Self::Srgb => [0.64, 0.33, 0.3, 0.6, 0.15, 0.06, 0.3127, 0.329],
            Self::AcesCg => [0.713, 0.293, 0.165, 0.83, 0.128, 0.044, 0.32168, 0.33767],
            Self::Rec2020 => [0.708, 0.292, 0.17, 0.797, 0.131, 0.046, 0.3127, 0.329],
            Self::P3D65 => [0.68, 0.32, 0.265, 0.69, 0.15, 0.06, 0.3127, 0.329],
        }
    }
    pub fn encoding(self) -> &'static str {
        match self {
            Self::Srgb => "RGB_D65_SRG_Rel_Lin",
            Self::AcesCg => "RGB_0.32168;0.33767_0.713;0.293;0.165;0.830;0.128;0.044_Rel_Lin",
            Self::Rec2020 => "RGB_D65_202_Rel_Lin",
            Self::P3D65 => "RGB_D65_DCI_Rel_Lin",
        }
    }
}

/// Validate independently inspected JXL color metadata. Sample values and
/// original-file safety require separate verification.
pub fn verify_output_color(report: &str, color: LinearColor) -> Result<(), &'static str> {
    let one = |key: &str| -> Option<&str> {
        let mut values = report.lines().filter_map(|line| {
            let (name, value) = line.trim().split_once(':')?;
            name.eq_ignore_ascii_case(key).then_some(value.trim())
        });
        let value = values.next()?;
        if values.next().is_some() {
            None
        } else {
            Some(value)
        }
    };
    if !report
        .to_ascii_lowercase()
        .contains("32-bit float (8 exponent bits)")
        || !one("Color space").is_some_and(|v| v.eq_ignore_ascii_case("RGB"))
        || !one("Transfer function").is_some_and(|v| v.eq_ignore_ascii_case("Linear"))
    {
        return Err("EXR float precision or linear RGB color was not preserved");
    }
    let white = one("White point").ok_or("Missing or ambiguous white point")?;
    let primaries = one("Primaries").ok_or("Missing or ambiguous primaries")?;
    if color != LinearColor::AcesCg {
        let expected = match color {
            LinearColor::Srgb => "sRGB",
            LinearColor::Rec2020 => "Rec.2100",
            LinearColor::P3D65 => "P3",
            LinearColor::AcesCg => unreachable!(),
        };
        if !white.eq_ignore_ascii_case("D65") || primaries != expected {
            return Err("EXR color primaries or white point were not preserved");
        }
        return Ok(());
    }
    fn coordinates(text: &str) -> Option<Vec<f32>> {
        let mut values = Vec::new();
        for part in text.split([',', '(', ')']) {
            let part = part.trim();
            if let Some(number) = part.strip_prefix("x=").or_else(|| part.strip_prefix("y=")) {
                let value = number.parse::<f32>().ok()?;
                if !value.is_finite() {
                    return None;
                }
                values.push(value);
            }
        }
        Some(values)
    }
    if !white.starts_with("Custom") || !primaries.starts_with("Custom") {
        return Err("ACEScg metadata is missing");
    }
    let mut values = coordinates(primaries).ok_or("Invalid ACEScg primaries")?;
    values.extend(coordinates(white).ok_or("Invalid ACEScg white point")?);
    if values.len() != 8
        || values
            .iter()
            .zip(color.chromaticities())
            .any(|(actual, expected)| (*actual - expected).abs() > 0.000011)
    {
        return Err("ACEScg primaries or white point were not preserved");
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelGroup {
    pub layer: String,
    pub channels: Vec<String>,
    pub omitted_channels: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    pub channels: Vec<String>,
    pub groups: Vec<ChannelGroup>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub width: u32,
    pub height: u32,
    pub alpha: bool,
    pub single_channel: bool,
    pub normalized_pixel_aspect: Option<f32>,
    pub color: LinearColor,
    pub assumed_color: bool,
}

struct Attribute<'a> {
    kind: &'a str,
    bytes: &'a [u8],
}
fn invalid(message: &'static str) -> ExrError {
    ExrError::Invalid(message)
}
fn read_cstr<'a>(data: &'a [u8], pos: &mut usize) -> Result<&'a str, ExrError> {
    let remaining = data.get(*pos..).ok_or(invalid("Truncated EXR header"))?;
    let n = remaining
        .iter()
        .position(|b| *b == 0)
        .ok_or(invalid("Unterminated EXR string"))?;
    if n > 255 || !remaining[..n].is_ascii() {
        return Err(invalid("Invalid EXR string"));
    }
    let value = std::str::from_utf8(&remaining[..n]).map_err(|_| invalid("Invalid EXR string"))?;
    *pos += n + 1;
    Ok(value)
}
fn u32_at(data: &[u8], pos: usize) -> Result<u32, ExrError> {
    let end = pos.checked_add(4).ok_or(invalid("Invalid EXR offset"))?;
    Ok(u32::from_le_bytes(
        data.get(pos..end)
            .ok_or(invalid("Truncated EXR header"))?
            .try_into()
            .unwrap(),
    ))
}
fn attributes(data: &[u8]) -> Result<BTreeMap<&str, Attribute<'_>>, ExrError> {
    if data.len() < 9 || u32_at(data, 0)? != 20000630 {
        return Err(invalid("Invalid EXR file"));
    }
    let version = u32_at(data, 4)?;
    if version & 255 != 2 || version & !0x000004ff != 0 {
        return Err(invalid(
            "Unsupported EXR version, tiled, deep or multipart file",
        ));
    }
    let mut pos = 8;
    let mut result = BTreeMap::new();
    loop {
        let name = read_cstr(data, &mut pos)?;
        if name.is_empty() {
            break;
        }
        let kind = read_cstr(data, &mut pos)?;
        let len = u32_at(data, pos)? as usize;
        pos += 4;
        let end = pos
            .checked_add(len)
            .filter(|n| *n <= data.len())
            .ok_or(invalid("Truncated EXR attribute"))?;
        if result
            .insert(
                name,
                Attribute {
                    kind,
                    bytes: &data[pos..end],
                },
            )
            .is_some()
        {
            return Err(invalid("Duplicate EXR attribute"));
        }
        pos = end;
    }
    Ok(result)
}
fn valid_layer(layer: &str) -> bool {
    layer.len() <= 250
        && layer
            .bytes()
            .all(|b| (0x20..=0x7e).contains(&b) && !b",{}=".contains(&b))
}
fn parse_channels(
    attrs: &BTreeMap<&str, Attribute<'_>>,
) -> Result<(Discovery, BTreeMap<String, bool>), ExrError> {
    let attr = attrs
        .get("channels")
        .ok_or(invalid("Missing EXR channels"))?;
    if attr.kind != "chlist" {
        return Err(invalid("Invalid EXR channels"));
    }
    let data = attr.bytes;
    let mut pos = 0;
    let mut entries = BTreeMap::new();
    let mut all = Vec::new();
    while pos < data.len() && data[pos] != 0 {
        let name = read_cstr(data, &mut pos)?.to_owned();
        let end = pos
            .checked_add(16)
            .filter(|end| *end <= data.len())
            .ok_or(invalid("Truncated EXR channel"))?;
        let valid = matches!(u32_at(data, pos)?, 1 | 2)
            && u32_at(data, pos + 8)? == 1
            && u32_at(data, pos + 12)? == 1;
        if entries.insert(name.clone(), valid).is_some() {
            return Err(invalid("Duplicate EXR channel"));
        }
        all.push(name);
        pos = end;
    }
    if pos + 1 != data.len() || data.get(pos) != Some(&0) {
        return Err(invalid("Invalid EXR channel terminator"));
    }
    let mut layers = BTreeSet::new();
    for name in &all {
        if name == "R" {
            layers.insert("");
        } else if let Some(layer) = name.strip_suffix(".R") {
            layers.insert(layer);
        }
    }
    let mut groups = Vec::new();
    for layer in layers {
        if !valid_layer(layer) {
            continue;
        }
        let prefix = if layer.is_empty() {
            String::new()
        } else {
            format!("{layer}.")
        };
        let mut selected: Vec<String> = ["R", "G", "B"]
            .into_iter()
            .map(|c| format!("{prefix}{c}"))
            .collect();
        if !selected.iter().all(|c| entries.get(c) == Some(&true)) {
            continue;
        }
        let alpha = format!("{prefix}A");
        if let Some(valid) = entries.get(&alpha) {
            if !valid {
                continue;
            }
            selected.push(alpha);
        }
        let omitted_channels = all
            .iter()
            .filter(|n| !selected.contains(n))
            .cloned()
            .collect();
        groups.push(ChannelGroup {
            layer: layer.into(),
            channels: selected,
            omitted_channels,
        });
    }
    Ok((
        Discovery {
            channels: all,
            groups,
        },
        entries,
    ))
}
pub fn discover_channels(data: &[u8]) -> Result<Discovery, ExrError> {
    Ok(parse_channels(&attributes(data)?)?.0)
}

fn floats<const N: usize>(attr: &Attribute<'_>, kind: &str) -> Result<[f32; N], ExrError> {
    if attr.kind != kind || attr.bytes.len() != N * 4 {
        return Err(invalid("Invalid EXR color metadata"));
    }
    let mut result = [0.0; N];
    for (i, value) in result.iter_mut().enumerate() {
        *value = f32::from_le_bytes(attr.bytes[i * 4..i * 4 + 4].try_into().unwrap());
        if !value.is_finite() {
            return Err(invalid("Non-finite EXR color metadata"));
        }
    }
    Ok(result)
}
fn resolve_color(
    attrs: &BTreeMap<&str, Attribute<'_>>,
    assumption: Option<LinearColor>,
) -> Result<(LinearColor, bool), ExrError> {
    let (color, assumed) = match attrs.get("chromaticities") {
        None => (assumption.ok_or(ExrError::NeedsColor)?, true),
        Some(attr) => {
            let values = floats::<8>(attr, "chromaticities")?;
            let color = [
                LinearColor::Srgb,
                LinearColor::AcesCg,
                LinearColor::Rec2020,
                LinearColor::P3D65,
            ]
            .into_iter()
            .find(|color| {
                values
                    .iter()
                    .zip(color.chromaticities())
                    .all(|(a, b)| (*a - b).abs() <= 0.0001)
            })
            .ok_or(invalid("Unsupported EXR chromaticities"))?;
            (color, false)
        }
    };
    if let Some(attr) = attrs.get("adoptedNeutral") {
        let white = floats::<2>(attr, "v2f")?;
        let expected = color.chromaticities();
        if (white[0] - expected[6]).abs() > 0.0001 || (white[1] - expected[7]).abs() > 0.0001 {
            return Err(invalid("EXR adopted neutral does not match white point"));
        }
    }
    Ok((color, assumed))
}
fn window(attrs: &BTreeMap<&str, Attribute<'_>>, name: &str) -> Result<[i32; 4], ExrError> {
    let attr = attrs.get(name).ok_or(invalid("Missing EXR image window"))?;
    if attr.kind != "box2i" || attr.bytes.len() != 16 {
        return Err(invalid("Invalid EXR image window"));
    }
    let mut values = [0; 4];
    for (i, v) in values.iter_mut().enumerate() {
        *v = i32::from_le_bytes(attr.bytes[i * 4..i * 4 + 4].try_into().unwrap());
    }
    Ok(values)
}
/// Caller must first capture and later revalidate the source identity. An
/// assumption is used only when chromaticities are absent, never to override them.
pub fn inspect_header(
    data: &[u8],
    assumption: Option<LinearColor>,
    selected_layer: Option<&str>,
) -> Result<Header, ExrError> {
    let attrs = attributes(data)?;
    for name in attrs.keys() {
        let lower = name.to_ascii_lowercase();
        if [
            "icc",
            "aces",
            "colorspace",
            "colourspace",
            "renderingtransform",
            "lookmodtransform",
            "ocio",
        ]
        .iter()
        .any(|s| lower.contains(s))
            || *name == "whiteLuminance"
        {
            return Err(invalid("Unsupported EXR color attribute"));
        }
    }
    if selected_layer.is_some_and(|layer| !valid_layer(layer)) {
        return Err(invalid("Invalid EXR layer"));
    }
    let (discovery, entries) = parse_channels(&attrs)?;
    let group = discovery
        .groups
        .iter()
        .find(|g| g.layer == selected_layer.unwrap_or(""));
    let single = selected_layer.is_none()
        && discovery.channels.len() == 1
        && entries.get("R") == Some(&true);
    if !single
        && (group.is_none()
            || (selected_layer.is_none() && !group.unwrap().omitted_channels.is_empty()))
    {
        return Err(ExrError::NeedsChannels);
    }
    let alpha = group.is_some_and(|g| g.channels.len() == 4);
    if alpha
        && attrs.keys().any(|name| {
            let n = name.to_ascii_lowercase();
            ["unassociated", "premult", "alpha"]
                .iter()
                .any(|s| n.contains(s))
        })
    {
        return Err(invalid("Unsupported EXR alpha association metadata"));
    }
    let data_window = window(&attrs, "dataWindow")?;
    let display_window = window(&attrs, "displayWindow")?;
    if data_window != display_window
        || data_window[0] != 0
        || data_window[1] != 0
        || data_window[2] < 0
        || data_window[3] < 0
    {
        return Err(invalid("Unsupported EXR image window"));
    }
    let aspect = floats::<1>(
        attrs
            .get("pixelAspectRatio")
            .ok_or(invalid("Missing EXR pixel aspect"))?,
        "float",
    )?[0];
    if (aspect - 1.0).abs() > 0.000001 {
        return Err(invalid("Unsupported EXR pixel aspect"));
    }
    let (color, assumed_color) = if single {
        (LinearColor::Srgb, false)
    } else {
        resolve_color(&attrs, assumption)?
    };
    Ok(Header {
        width: data_window[2] as u32 + 1,
        height: data_window[3] as u32 + 1,
        alpha,
        single_channel: single,
        normalized_pixel_aspect: (aspect != 1.0).then_some(aspect),
        color,
        assumed_color,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verifies_output_color_and_rejects_ambiguous_fields() {
        let srgb = "JPEG XL image, 32-bit float (8 exponent bits)\nColor space: RGB\nTransfer function: Linear\nWhite point: D65\nPrimaries: sRGB\n";
        assert!(verify_output_color(srgb, LinearColor::Srgb).is_ok());
        assert!(verify_output_color(&format!("{srgb}Primaries: P3\n"), LinearColor::Srgb).is_err());
        assert!(verify_output_color(srgb, LinearColor::P3D65).is_err());
        let aces = "JPEG XL image, 32-bit float (8 exponent bits)\nColor space: RGB\nTransfer function: Linear\nWhite point: Custom (x=0.32168,y=0.33767)\nPrimaries: Custom - red(x=0.713,y=0.293), green(x=0.165,y=0.83), blue(x=0.128,y=0.044)\n";
        assert!(verify_output_color(aces, LinearColor::AcesCg).is_ok());
        assert!(
            verify_output_color(&aces.replace("0.32168", "0.33"), LinearColor::AcesCg).is_err()
        );
    }
    fn attribute(out: &mut Vec<u8>, name: &str, kind: &str, data: &[u8]) {
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        out.extend_from_slice(kind.as_bytes());
        out.push(0);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    }
    fn channels(names: &[(&str, u32, u32)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (name, kind, sampling) in names {
            bytes.extend_from_slice(name.as_bytes());
            bytes.push(0);
            bytes.extend_from_slice(&kind.to_le_bytes());
            bytes.extend_from_slice(&[0; 4]);
            bytes.extend_from_slice(&sampling.to_le_bytes());
            bytes.extend_from_slice(&sampling.to_le_bytes());
        }
        bytes.push(0);
        bytes
    }
    fn fixture(
        names: &[(&str, u32, u32)],
        color: Option<LinearColor>,
        extra: Option<(&str, &str, Vec<u8>)>,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&20000630u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        attribute(&mut out, "channels", "chlist", &channels(names));
        let window: Vec<u8> = [0i32, 0, 9, 4]
            .into_iter()
            .flat_map(i32::to_le_bytes)
            .collect();
        attribute(&mut out, "dataWindow", "box2i", &window);
        attribute(&mut out, "displayWindow", "box2i", &window);
        attribute(&mut out, "pixelAspectRatio", "float", &1f32.to_le_bytes());
        if let Some(color) = color {
            let bytes: Vec<u8> = color
                .chromaticities()
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect();
            attribute(&mut out, "chromaticities", "chromaticities", &bytes);
        }
        if let Some((name, kind, bytes)) = extra {
            attribute(&mut out, name, kind, &bytes);
        }
        out.push(0);
        out
    }
    const RGB: &[(&str, u32, u32)] = &[("R", 1, 1), ("G", 1, 1), ("B", 1, 1)];
    #[test]
    fn tagged_rgb_is_inspected_without_assumption() {
        for color in [
            LinearColor::Srgb,
            LinearColor::AcesCg,
            LinearColor::Rec2020,
            LinearColor::P3D65,
        ] {
            let header = inspect_header(
                &fixture(RGB, Some(color), None),
                Some(LinearColor::Srgb),
                None,
            )
            .unwrap();
            assert_eq!(
                (
                    header.width,
                    header.height,
                    header.color,
                    header.assumed_color
                ),
                (10, 5, color, false)
            );
        }
    }
    #[test]
    fn missing_color_requires_explicit_assumption() {
        let data = fixture(RGB, None, None);
        assert_eq!(inspect_header(&data, None, None), Err(ExrError::NeedsColor));
        let h = inspect_header(&data, Some(LinearColor::AcesCg), None).unwrap();
        assert!(h.assumed_color);
        assert_eq!(h.color, LinearColor::AcesCg);
    }
    #[test]
    fn layers_require_explicit_selection_and_report_omitted() {
        let data = fixture(
            &[
                ("R", 1, 1),
                ("G", 1, 1),
                ("B", 1, 1),
                ("depth.R", 2, 1),
                ("depth.G", 2, 1),
                ("depth.B", 2, 1),
            ],
            Some(LinearColor::Srgb),
            None,
        );
        assert_eq!(
            inspect_header(&data, None, None),
            Err(ExrError::NeedsChannels)
        );
        assert_eq!(discover_channels(&data).unwrap().groups.len(), 2);
        assert!(inspect_header(&data, None, Some("depth")).is_ok());
        assert!(inspect_header(&data, None, Some("bad,layer")).is_err());
    }
    #[test]
    fn rejects_invalid_channel_and_alpha_metadata() {
        let bad = fixture(
            &[("R", 1, 1), ("G", 1, 2), ("B", 1, 1)],
            Some(LinearColor::Srgb),
            None,
        );
        assert_eq!(
            inspect_header(&bad, None, None),
            Err(ExrError::NeedsChannels)
        );
        let alpha = fixture(
            &[("R", 1, 1), ("G", 1, 1), ("B", 1, 1), ("A", 1, 1)],
            Some(LinearColor::Srgb),
            Some(("premultiplied", "int", vec![1, 0, 0, 0])),
        );
        assert!(inspect_header(&alpha, None, None).is_err());
    }
    #[test]
    fn rejects_unsupported_color_and_bad_headers() {
        let data = fixture(
            RGB,
            Some(LinearColor::Srgb),
            Some(("whiteLuminance", "float", 1f32.to_le_bytes().to_vec())),
        );
        assert!(inspect_header(&data, Some(LinearColor::Srgb), None).is_err());
        let mut data = fixture(RGB, None, None);
        data[5] |= 2;
        assert!(inspect_header(&data, None, None).is_err());
        assert!(discover_channels(&[0; 8]).is_err());
    }
    #[test]
    fn single_half_channel_is_supported_but_uint_is_not() {
        let h = inspect_header(&fixture(&[("R", 1, 1)], None, None), None, None).unwrap();
        assert!(h.single_channel);
        assert_eq!(
            inspect_header(&fixture(&[("R", 0, 1)], None, None), None, None),
            Err(ExrError::NeedsChannels)
        );
    }
    #[test]
    fn rejects_mismatched_adopted_white_and_duplicate_attributes() {
        let white: Vec<u8> = [0.1f32, 0.1]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        assert!(inspect_header(
            &fixture(
                RGB,
                Some(LinearColor::Srgb),
                Some(("adoptedNeutral", "v2f", white))
            ),
            None,
            None
        )
        .is_err());
        let duplicate = fixture(RGB, None, Some(("dataWindow", "box2i", vec![0; 16])));
        assert!(discover_channels(&duplicate).is_err());
    }
    #[test]
    fn inspects_real_openimageio_rgb_fixture_when_available() {
        let binary = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/oiiotool.exe");
        if !binary.is_file() {
            return;
        }
        let root =
            std::env::temp_dir().join(format!("jxl-exr-inspection-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("fixture.exr");
        let status = std::process::Command::new(binary)
            .args(["--create", "2x2", "3", "-d", "half", "-o"])
            .arg(&source)
            .status()
            .unwrap();
        assert!(status.success());
        let bytes = std::fs::read(&source).unwrap();
        let info = inspect_header(&bytes, Some(LinearColor::Srgb), None).unwrap();
        assert_eq!((info.width, info.height, info.alpha), (2, 2, false));
        assert_eq!(std::fs::read(&source).unwrap(), bytes);
        std::fs::remove_file(source).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
