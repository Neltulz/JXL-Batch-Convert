//! Pure construction of cjxl arguments; this module does not launch processes.

use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderSettings {
    pub output_bit_depth: OutputBitDepth,
    pub force_vardct: bool,
    pub effort: u8,
    pub faster_decoding: u8,
    pub alpha_distance: f64,
    pub keep_invisible: bool,
    pub progressive: bool,
    pub group_order: String,
    pub buffering: String,
    pub distance: f64,
    pub math_mode: String,
    pub noise: bool,
    pub noise_iso: f64,
}

#[derive(Debug, Clone)]
pub enum OutputBitDepth {
    Auto,
    Bits(u8),
}

impl<'de> Deserialize<'de> for OutputBitDepth {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Value {
            Name(String),
            Bits(u8),
        }
        match Value::deserialize(deserializer)? {
            Value::Name(value) if value == "auto" => Ok(Self::Auto),
            Value::Bits(bits @ (8 | 10 | 12 | 16)) => Ok(Self::Bits(bits)),
            _ => Err(serde::de::Error::custom("Invalid output bit depth")),
        }
    }
}

impl OutputBitDepth {
    fn is_auto(&self) -> bool {
        matches!(self, Self::Auto)
    }

    pub(crate) fn resolve(&self, source_depth: u8) -> u8 {
        match self {
            Self::Auto => source_depth,
            Self::Bits(bits) => *bits,
        }
    }
}

impl EncoderSettings {
    pub(crate) fn needs_jpeg_pixel_encoding(&self) -> bool {
        self.force_vardct || !self.output_bit_depth.is_auto()
    }

    pub(crate) fn has_transparency_overrides(&self) -> bool {
        self.alpha_distance != 0.0 || !self.keep_invisible
    }

    pub(crate) fn has_advanced_pixel_options(&self) -> bool {
        self.progressive
            || self.faster_decoding != 0
            || self.has_transparency_overrides()
            || self.buffering != "auto"
    }
}

pub fn encoder_arguments(
    input: &Path,
    output: &Path,
    settings: &EncoderSettings,
    threads: i32,
    jpeg_transcode: bool,
) -> Vec<String> {
    let jpeg = input.extension().and_then(|v| v.to_str()).is_some_and(|v| {
        matches!(
            v.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "jpe" | "jfif"
        )
    });
    let transcode =
        settings.output_bit_depth.is_auto() && jpeg && (jpeg_transcode || !settings.force_vardct);
    let mut args = vec![
        input.to_string_lossy().into_owned(),
        output.to_string_lossy().into_owned(),
        format!("--num_threads={threads}"),
        format!("--effort={}", settings.effort),
        "--container=1".into(),
        format!("--lossless_jpeg={}", u8::from(transcode)),
    ];
    if settings.effort == 11 {
        args.push("--allow_expert_options".into());
    }
    if !transcode {
        if settings.faster_decoding != 0 {
            args.push(format!("--faster_decoding={}", settings.faster_decoding));
        }
        if !jpeg {
            if settings.alpha_distance != 0.0 {
                args.push(format!("--alpha_distance={}", settings.alpha_distance));
            }
            args.push(format!(
                "--keep_invisible={}",
                u8::from(settings.keep_invisible)
            ));
        }
        if settings.progressive && settings.group_order != "auto" {
            args.push(format!(
                "--group_order={}",
                if settings.group_order == "scanline" {
                    0
                } else {
                    1
                }
            ));
        }
        if settings.buffering != "auto" {
            args.push(format!(
                "--buffering={}",
                if settings.buffering == "full" { 0 } else { 1 }
            ));
        }
        if let OutputBitDepth::Bits(bits) = settings.output_bit_depth {
            args.push(format!("--override_bitdepth={bits}"));
        }
        args.push(format!("--distance={}", settings.distance));
        args.push(format!(
            "--modular={}",
            u8::from(settings.distance == 0.0 || settings.math_mode == "modular")
        ));
        if settings.progressive {
            args.push("--progressive".into());
        }
        if settings.noise && settings.distance > 0.0 && settings.math_mode == "vardct" {
            args.push(format!("--photon_noise_iso={}", settings.noise_iso));
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_output_depths() {
        assert!(serde_json::from_str::<OutputBitDepth>("\"auto\"").is_ok());
        assert!(serde_json::from_str::<OutputBitDepth>("16").is_ok());
        assert!(serde_json::from_str::<OutputBitDepth>("\"other\"").is_err());
        assert!(serde_json::from_str::<OutputBitDepth>("32").is_err());
    }
    fn settings() -> EncoderSettings {
        EncoderSettings {
            output_bit_depth: OutputBitDepth::Auto,
            force_vardct: true,
            effort: 7,
            faster_decoding: 0,
            alpha_distance: 0.0,
            keep_invisible: true,
            progressive: false,
            group_order: "auto".into(),
            buffering: "auto".into(),
            distance: 1.0,
            math_mode: "vardct".into(),
            noise: false,
            noise_iso: 10.0,
        }
    }
    fn args(s: &EncoderSettings, input: &str, transcode: bool) -> Vec<String> {
        encoder_arguments(Path::new(input), Path::new("out.jxl"), s, 2, transcode)
    }
    #[test]
    fn zero_distance_uses_modular() {
        let mut s = settings();
        s.distance = 0.0;
        let a = args(&s, "a.png", false);
        assert!(a.contains(&"--distance=0".into()));
        assert!(a.contains(&"--modular=1".into()));
    }
    #[test]
    fn jpeg_fallback_does_not_apply_pixel_options() {
        let a = args(&settings(), "a.JPEG", true);
        assert!(a.contains(&"--lossless_jpeg=1".into()));
        assert!(!a.iter().any(|x| x.starts_with("--distance=")));
    }
    #[test]
    fn explicit_depth_disables_jpeg_transcoding() {
        let mut s = settings();
        s.output_bit_depth = OutputBitDepth::Bits(16);
        let a = args(&s, "a.jpg", true);
        assert!(a.contains(&"--lossless_jpeg=0".into()));
        assert!(a.contains(&"--override_bitdepth=16".into()));
    }
    #[test]
    fn expert_effort_is_explicit() {
        let mut s = settings();
        s.effort = 11;
        assert!(args(&s, "a.png", false).contains(&"--allow_expert_options".into()));
    }
}
