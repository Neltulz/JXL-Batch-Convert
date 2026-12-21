//! Strict private validation of per-file choices. This module does not grant
//! filesystem access or authorize conversion; callers must bind choices to a
//! freshly captured source identity before acting on reviewed content.
use crate::source_identity::SourceIdentity;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EncodingOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_bit_depth: Option<Value>,
}
impl EncodingOverride {
    pub(crate) fn apply_to(&self, base: &crate::encoder_arguments::EncoderSettings) -> crate::encoder_arguments::EncoderSettings {
        let mut effective = base.clone();
        if let Some(distance) = self.distance { effective.distance = distance; }
        if let Some(effort) = self.effort { effective.effort = effort; }
        if let Some(depth) = &self.output_bit_depth {
            // Choices are validated on admission and again when read from the checkpoint.
            effective.output_bit_depth = serde_json::from_value(depth.clone())
                .unwrap_or(crate::encoder_arguments::OutputBitDepth::Bits(0));
        }
        effective
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExrSelection {
    pub layer: String,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Color {
    RequireMetadata,
    Srgb,
    LinearSrgb,
    Acescg,
    LinearRec2020,
    LinearP3,
}
/// Private reviewed IFF alpha interpretation; absent means review is required.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum IffAlpha {
    Straight,
    Premultiplied,
}
#[derive(Clone, Debug, Default)]
pub struct Choices {
    pub colors: HashMap<String, Option<Color>>,
    pub encoding: HashMap<String, Option<EncodingOverride>>,
    pub selections: HashMap<String, Option<ExrSelection>>,
    pub identities: HashMap<String, Option<SourceIdentity>>,
    pub iff_alpha: HashMap<String, Option<IffAlpha>>,
}
fn valid_identity_schema(identity: &Value) -> bool {
    identity.as_object().is_some_and(|map| {
        map.len() == 6
            && ["device", "inode", "size", "modified", "changed", "sha256"]
                .iter()
                .all(|key| map.contains_key(*key))
    })
}
impl Choices {
    /// Parse the DesktopApi maps with explicit bounds and key validation.
    /// Empty and null maps carry no choices.
    pub fn parse_maps(
        ids: &[String],
        colors: Option<Value>,
        encoding: Option<Value>,
        selections: Option<Value>,
        identities: Option<Value>,
    ) -> Result<Self, &'static str> {
        fn parse<T: serde::de::DeserializeOwned>(
            value: Option<Value>,
        ) -> Result<HashMap<String, Option<T>>, &'static str> {
            match value {
                None | Some(Value::Null) => Ok(HashMap::new()),
                Some(value) => {
                    serde_json::from_value(value).map_err(|_| "Invalid per-file choices")
                }
            }
        }
        if let Some(Value::Object(map)) = identities.as_ref() {
            for identity in map.values().filter(|value| !value.is_null()) {
                if !valid_identity_schema(identity) {
                    return Err("Invalid identity schema");
                }
            }
        }
        let choices = Self {
            colors: parse(colors)?,
            encoding: parse(encoding)?,
            selections: parse(selections)?,
            identities: parse(identities)?,
            iff_alpha: HashMap::new(),
        };
        choices.validate(ids)?;
        Ok(choices)
    }
    pub fn validate(&self, ids: &[String]) -> Result<(), &'static str> {
        let selected: HashSet<&str> = ids.iter().map(String::as_str).collect();
        if ids.len() > 10_000
            || selected.len() != ids.len()
            || selected.iter().any(|id| uuid::Uuid::parse_str(id).is_err())
        {
            return Err("Invalid file selection");
        }
        let valid_keys = |keys: Vec<&String>| {
            keys.len() <= selected.len() && keys.iter().all(|k| selected.contains(k.as_str()))
        };
        if !valid_keys(self.colors.keys().collect())
            || !valid_keys(self.encoding.keys().collect())
            || !valid_keys(self.selections.keys().collect())
            || !valid_keys(self.identities.keys().collect())
            || !valid_keys(self.iff_alpha.keys().collect())
        {
            return Err("Unselected file override");
        }
        for value in self.encoding.values().flatten() {
            if value
                .distance
                .is_some_and(|v| !v.is_finite() || !(0.0..=25.0).contains(&v))
                || value.effort.is_some_and(|v| !(1..=11).contains(&v))
                || value.output_bit_depth.as_ref().is_some_and(|v| {
                    v.as_str() != Some("auto")
                        && !v.as_u64().is_some_and(|n| matches!(n, 8 | 10 | 12 | 16))
                })
            {
                return Err("Invalid encoding override");
            }
        }
        for selection in self.selections.values().flatten() {
            if selection.layer.len() > 250
                || !selection
                    .layer
                    .bytes()
                    .all(|b| (0x20..=0x7e).contains(&b) && !b",{}=".contains(&b))
            {
                return Err("Invalid EXR selection");
            }
        }
        for identity in self.identities.values().flatten() {
            if [
                &identity.device,
                &identity.inode,
                &identity.modified,
                &identity.changed,
            ]
            .iter()
            .any(|s| s.is_empty() || s.len() > 128)
                || identity.size > 9_007_199_254_740_991
                || identity.sha256.len() != 64
                || !identity
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err("Invalid reviewed identity");
            }
        }
        Ok(())
    }
}
/// Versioned, optional checkpoint payload. Its identity is evidence to compare
/// against a fresh trusted observation, never authorization to resume work.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredChoices {
    pub version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<EncodingOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<ExrSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_identity: Option<SourceIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iff_alpha: Option<IffAlpha>,
}
impl StoredChoices {
    pub fn parse(value: &Value, id: &str, extension: &str) -> Result<Self, &'static str> {
        if let Some(identity) = value.get("reviewedIdentity") {
            if !identity.is_null()
                && !identity.as_object().is_some_and(|map| {
                    map.len() == 6
                        && ["device", "inode", "size", "modified", "changed", "sha256"]
                            .iter()
                            .all(|k| map.contains_key(*k))
                })
            {
                return Err("Invalid identity schema");
            }
        }
        let stored: Self =
            serde_json::from_value(value.clone()).map_err(|_| "Invalid saved choices")?;
        if stored.version != 1
            || ((stored.color.is_some()
                || stored.selection.is_some()
                || stored.encoding.is_some()
                || stored.iff_alpha.is_some())
                && stored.reviewed_identity.is_none())
        {
            return Err("Invalid saved choices version or identity");
        }
        match (
            extension.to_ascii_lowercase().trim_start_matches('.'),
            stored.color.as_ref(),
        ) {
            (
                "iff",
                Some(Color::RequireMetadata | Color::Srgb | Color::LinearSrgb | Color::Acescg),
            )
            | ("jxr" | "wdp" | "hdp", Some(Color::Srgb))
            | (
                "exr",
                Some(
                    Color::RequireMetadata
                    | Color::LinearSrgb
                    | Color::Acescg
                    | Color::LinearRec2020
                    | Color::LinearP3,
                ),
            )
            | (_, None) => (),
            _ => return Err("Color does not match source format"),
        }
        if stored.selection.is_some()
            && !extension.eq_ignore_ascii_case("exr")
            && !extension.eq_ignore_ascii_case(".exr")
        {
            return Err("Selection does not match source format");
        }
        if stored.iff_alpha.is_some()
            && !extension
                .trim_start_matches('.')
                .eq_ignore_ascii_case("iff")
        {
            return Err("Alpha association does not match source format");
        }
        let mut choices = Choices::default();
        choices
            .encoding
            .insert(id.to_owned(), stored.encoding.clone());
        choices
            .identities
            .insert(id.to_owned(), stored.reviewed_identity.clone());
        choices
            .selections
            .insert(id.to_owned(), stored.selection.clone());
        choices.validate(&[id.to_owned()])?;
        Ok(stored)
    }
}
/// Resolve one immutable choice only after the catalog source was fingerprinted.
/// Unsupported choices are returned as a per-file review rather than weakening
/// the narrow verified encoders' contracts.
#[derive(Debug)]
pub enum Resolution {
    Supported {
        color: Option<Color>,
        encoding: crate::pixel_conversion::PngEncoding,
    },
    NeedsReview {
        issue: Option<&'static str>,
        reason: &'static str,
    },
}
impl Choices {
    pub fn resolve(
        &self,
        id: &str,
        extension: &str,
        identity: &SourceIdentity,
        global: &crate::pixel_conversion::PngEncoding,
    ) -> Resolution {
        use crate::encoder_arguments::OutputBitDepth;
        let color = self.colors.get(id).and_then(|v| v.clone());
        let reviewed = self.identities.get(id).and_then(|v| v.as_ref());
        let selection = self.selections.get(id).and_then(|v| v.as_ref());
        if (color.is_some() || selection.is_some()) && reviewed != Some(identity) {
            return Resolution::NeedsReview {
                issue: Some("source-changed"),
                reason: "Review this source again before applying its choices.",
            };
        }
        if selection.is_some() {
            return Resolution::NeedsReview {
                issue: Some("exr-channels"),
                reason: "EXR channel selection is not supported by this conversion path.",
            };
        }
        match (extension, color.as_ref()) {
            ("iff", Some(Color::Srgb | Color::RequireMetadata))
            | ("exr", Some(Color::LinearSrgb | Color::RequireMetadata))
            | (_, None) => (),
            ("iff", Some(_)) => {
                return Resolution::NeedsReview {
                    issue: None,
                    reason: "This IFF color interpretation is not yet supported.",
                }
            }
            ("exr", Some(_)) => {
                return Resolution::NeedsReview {
                    issue: None,
                    reason: "This EXR color interpretation is not yet supported.",
                }
            }
            _ => {
                return Resolution::NeedsReview {
                    issue: None,
                    reason: "Color interpretation does not apply to this source format.",
                }
            }
        }
        let mut encoder = global.encoder().clone();
        if let Some(settings) = self.encoding.get(id).and_then(|v| v.as_ref()) {
            if let Some(distance) = settings.distance {
                encoder.distance = distance;
            }
            if let Some(effort) = settings.effort {
                encoder.effort = effort;
            }
            if let Some(depth) = &settings.output_bit_depth {
                encoder.output_bit_depth = if depth.as_str() == Some("auto") {
                    OutputBitDepth::Auto
                } else if let Some(bits) = depth.as_u64().and_then(|n| u8::try_from(n).ok()) {
                    OutputBitDepth::Bits(bits)
                } else {
                    return Resolution::NeedsReview {
                        issue: None,
                        reason: "Unsupported output bit depth.",
                    };
                };
            }
        }
        match crate::pixel_conversion::PngEncoding::new(encoder, global.threads()) {
            Ok(encoding) => Resolution::Supported { color, encoding },
            Err(_) => Resolution::NeedsReview {
                issue: None,
                reason: "These per-file encoding settings are not yet supported.",
            },
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_unknown_ids_and_invalid_overrides() {
        let id = uuid::Uuid::new_v4().to_string();
        let mut c = Choices::default();
        c.encoding.insert(
            id.clone(),
            Some(EncodingOverride {
                distance: Some(26.0),
                effort: None,
                output_bit_depth: None,
            }),
        );
        assert!(c.validate(std::slice::from_ref(&id)).is_err());
        c.encoding.get_mut(&id).unwrap().as_mut().unwrap().distance = Some(0.5);
        assert!(c.validate(std::slice::from_ref(&id)).is_ok());
        assert!(c.validate(&[uuid::Uuid::new_v4().to_string()]).is_err());
    }
    #[test]
    fn per_file_encodings_are_independent_and_color_is_bound_to_identity() {
        let id = uuid::Uuid::new_v4().to_string();
        let identity = SourceIdentity {
            device: "1".into(),
            inode: "2".into(),
            size: 10,
            modified: "3".into(),
            changed: "4".into(),
            sha256: "a".repeat(64),
        };
        let mut choices = Choices::default();
        choices.encoding.insert(
            id.clone(),
            Some(EncodingOverride {
                distance: Some(0.5),
                effort: Some(5),
                output_bit_depth: None,
            }),
        );
        let global = crate::pixel_conversion::PngEncoding::default();
        match choices.resolve(&id, "png", &identity, &global) {
            Resolution::Supported { encoding, .. } => {
                assert_eq!(encoding.encoder().distance, 0.5);
                assert_eq!(encoding.encoder().effort, 5);
            }
            _ => panic!("valid settings were rejected"),
        }
        assert_ne!(global.encoder().effort, 5);
        choices.colors.insert(id.clone(), Some(Color::Srgb));
        assert!(matches!(
            choices.resolve(&id, "iff", &identity, &global),
            Resolution::NeedsReview {
                issue: Some("source-changed"),
                ..
            }
        ));
        choices
            .identities
            .insert(id.clone(), Some(identity.clone()));
        assert!(matches!(
            choices.resolve(&id, "iff", &identity, &global),
            Resolution::Supported { .. }
        ));
        let mut changed = identity.clone();
        changed.sha256 = "b".repeat(64);
        assert!(matches!(
            choices.resolve(&id, "iff", &changed, &global),
            Resolution::NeedsReview {
                issue: Some("source-changed"),
                ..
            }
        ));
    }
    #[test]
    fn incoming_identity_rejects_extra_or_missing_fields() {
        let id = uuid::Uuid::new_v4().to_string();
        let mut identity = serde_json::json!({"device":"1","inode":"2","size":10,"modified":"3","changed":"4","sha256":"a".repeat(64)});
        let maps = |identity: Value| Some(serde_json::json!({id.clone(): identity}));
        assert!(Choices::parse_maps(
            std::slice::from_ref(&id),
            None,
            None,
            None,
            maps(identity.clone())
        )
        .is_ok());
        identity["unexpected"] = serde_json::json!(true);
        assert!(Choices::parse_maps(
            std::slice::from_ref(&id),
            None,
            None,
            None,
            maps(identity.clone())
        )
        .is_err());
        identity.as_object_mut().unwrap().remove("unexpected");
        identity.as_object_mut().unwrap().remove("sha256");
        assert!(
            Choices::parse_maps(std::slice::from_ref(&id), None, None, None, maps(identity))
                .is_err()
        );
    }
    #[test]
    fn invalid_color_and_unknown_fields_are_rejected() {
        assert!(serde_json::from_str::<Color>("\"display-p3\"").is_err());
        assert!(serde_json::from_str::<EncodingOverride>(r#"{"effort":7,"extra":1}"#).is_err());
    }
}
