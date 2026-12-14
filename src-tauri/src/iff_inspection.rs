//! Maya IFF metadata parsing and explicit source-color choice. This module does
//! not decode images or authorize changes to the original.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IffColor {
    Srgb,
    LinearSrgb,
    AcesCg,
}

impl IffColor {
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "srgb" => Ok(Self::Srgb),
            "linear-srgb" => Ok(Self::LinearSrgb),
            "acescg" => Ok(Self::AcesCg),
            _ => Err("IFF color interpretation requires review"),
        }
    }
    pub fn encoding(self) -> &'static str {
        match self {
            Self::Srgb => "RGB_D65_SRG_Rel_SRG",
            Self::LinearSrgb => "RGB_D65_SRG_Rel_Lin",
            Self::AcesCg => "RGB_0.32168;0.33767_0.713;0.293;0.165;0.830;0.128;0.044_Rel_Lin",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct IffInfo {
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub depth: u8,
}

/// Parse a single trusted oiiotool inspection report; ambiguous reports fail closed.
pub fn parse_oiio_report(report: &str) -> Result<IffInfo, &'static str> {
    let mut result = None;
    for line in report.lines() {
        let Some((_, fields)) = line.rsplit_once(": ") else {
            continue;
        };
        let fields: Vec<_> = fields.split(',').map(str::trim).collect();
        if fields.len() < 3 || !fields[2].to_ascii_lowercase().ends_with(" iff") {
            continue;
        }
        let (width, height) = fields[0].split_once('x').ok_or("Invalid IFF dimensions")?;
        let width = width
            .trim()
            .parse::<u32>()
            .map_err(|_| "Invalid IFF width")?;
        let height = height
            .trim()
            .parse::<u32>()
            .map_err(|_| "Invalid IFF height")?;
        let channel_field = fields[1].to_ascii_lowercase();
        let channels = channel_field
            .strip_suffix(" channel")
            .ok_or("Invalid IFF channels")?
            .trim()
            .parse::<u8>()
            .map_err(|_| "Invalid IFF channels")?;
        let depth = match fields[2].to_ascii_lowercase().as_str() {
            "uint8 iff" => 8,
            "uint16 iff" => 16,
            _ => return Err("Unsupported IFF precision"),
        };
        if width == 0 || height == 0 || ![3, 4].contains(&channels) || result.is_some() {
            return Err("Unsupported or ambiguous IFF image");
        }
        result = Some(IffInfo {
            width,
            height,
            channels,
            depth,
        });
    }
    result.ok_or("Unsupported or unrecognized Maya IFF image")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_supported_inspection() {
        assert_eq!(
            parse_oiio_report(r"C:\scene\image.iff : 2048 x 1024, 4 channel, uint16 iff").unwrap(),
            IffInfo {
                width: 2048,
                height: 1024,
                channels: 4,
                depth: 16
            }
        );
    }
    #[test]
    fn rejects_extra_channels_and_ambiguous_reports() {
        assert!(parse_oiio_report("x : 2 x 1, 5 channel, uint8 iff").is_err());
        assert!(parse_oiio_report(
            "x : 2 x 1, 3 channel, uint8 iff\ny : 2 x 1, 3 channel, uint8 iff"
        )
        .is_err());
    }
    #[test]
    fn unknown_color_is_not_guessed() {
        assert!(IffColor::parse("unknown").is_err());
        assert_eq!(
            IffColor::parse("linear-srgb").unwrap().encoding(),
            "RGB_D65_SRG_Rel_Lin"
        );
    }
}
