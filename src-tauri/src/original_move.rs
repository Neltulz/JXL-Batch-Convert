//! Conservative original-action planning only.
//!
//! A `Plan::Move` is a requested destination, never permission to move. It has
//! not reserved the name, validated open handles or journaled an action. There
//! is deliberately no API here that modifies either the original or output.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Keep,
    Move,
    Archive,
    Recycle,
    Delete,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtectedDestination {
    Configured,
    Custom,
    Input,
}

pub struct Settings<'a> {
    pub action: Action,
    pub protect_originals: bool,
    pub protected_action: Action,
    pub protected_destination: ProtectedDestination,
    pub keep_if_not_smaller: bool,
    pub original_subfolder: &'a str,
    pub custom_subfolder: &'a str,
    pub prefix: &'a str,
    pub suffix: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    Keep,
    Move(PathBuf),
    /// This planner does not implement archives, recycling or deletion.
    RequiresOtherAction(Action),
}

fn valid_windows_name(name: &str, max: usize) -> bool {
    if name.is_empty()
        || name.encode_utf16().count() > max
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c <= '\u{1f}' || "<>:\"/\\|?*".contains(c))
    {
        return false;
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    if matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") {
        return false;
    }
    !(stem.len() == 4
        && (stem.starts_with("com") || stem.starts_with("lpt"))
        && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

/// Only plans actions after the caller reports verified success. The plan must
/// still be rejected unless independent identity checks and durable recovery
/// complete immediately before any future filesystem action.
pub fn plan(
    source: &Path,
    settings: &Settings<'_>,
    input_bytes: u64,
    output_bytes: u64,
    conversion_verified: bool,
    has_protection_reasons: bool,
    review_choice: Option<Action>,
) -> Result<Plan, &'static str> {
    if !conversion_verified {
        return Ok(Plan::Keep);
    }
    if !source.is_absolute() {
        return Err("Source path must be absolute");
    }
    if !matches!(
        settings.action,
        Action::Keep | Action::Move | Action::Recycle | Action::Delete
    ) || !matches!(
        settings.protected_action,
        Action::Keep | Action::Move | Action::Archive
    ) {
        return Err("Invalid original action settings");
    }
    if review_choice.is_some_and(|v| {
        !matches!(
            v,
            Action::Move | Action::Archive | Action::Recycle | Action::Delete
        )
    }) {
        return Err("Invalid protected-original review action");
    }
    let extension = source.extension().and_then(|v| v.to_str()).unwrap_or("");
    let jpeg = matches!(
        extension.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "jpe" | "jfif"
    );
    let normal_jpeg =
        jpeg && review_choice.is_none() && settings.protected_action == Action::Archive;
    let protected = review_choice.is_some()
        || (!normal_jpeg && settings.protect_originals && has_protection_reasons);
    let action = if let Some(choice) = review_choice {
        choice
    } else if settings.keep_if_not_smaller && output_bytes >= input_bytes {
        Action::Keep
    } else if protected {
        settings.protected_action
    } else {
        settings.action
    };
    if action == Action::Keep
        || (action == Action::Move
            && protected
            && settings.protected_destination == ProtectedDestination::Input)
    {
        return Ok(Plan::Keep);
    }
    if action != Action::Move {
        return Ok(Plan::RequiresOtherAction(action));
    }

    let parent = source.parent().ok_or("Source directory missing")?;
    let basename = source
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("Source filename invalid")?;
    let stem = source
        .file_stem()
        .and_then(|v| v.to_str())
        .ok_or("Source filename invalid")?;
    let suffix = basename
        .strip_prefix(stem)
        .ok_or("Source filename invalid")?;
    let subfolder = if protected && settings.protected_destination == ProtectedDestination::Custom {
        settings.custom_subfolder
    } else {
        settings.original_subfolder
    };
    let name = format!("{}{stem}{}{suffix}", settings.prefix, settings.suffix);
    if !valid_windows_name(subfolder, 100) || !valid_windows_name(&name, 255) {
        return Err("Invalid Windows subfolder or moved-original filename");
    }
    Ok(Plan::Move(parent.join(subfolder).join(name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn settings() -> Settings<'static> {
        Settings {
            action: Action::Move,
            protect_originals: true,
            protected_action: Action::Archive,
            protected_destination: ProtectedDestination::Configured,
            keep_if_not_smaller: true,
            original_subfolder: "_JXLBC_Originals",
            custom_subfolder: "_Protected",
            prefix: "",
            suffix: " [original]",
        }
    }
    fn source() -> PathBuf {
        std::env::temp_dir().join("image.png")
    }
    #[test]
    fn failed_conversion_and_large_output_keep_original() {
        let s = settings();
        let p = source();
        assert_eq!(plan(&p, &s, 100, 50, false, false, None), Ok(Plan::Keep));
        assert_eq!(plan(&p, &s, 100, 100, true, false, None), Ok(Plan::Keep));
    }
    #[test]
    fn creates_only_a_candidate_for_moves() {
        let p = source();
        let s = settings();
        assert_eq!(
            plan(&p, &s, 100, 50, true, false, None),
            Ok(Plan::Move(
                p.parent()
                    .unwrap()
                    .join("_JXLBC_Originals")
                    .join("image [original].png")
            ))
        );
    }
    #[test]
    fn protected_input_location_is_kept_and_custom_folder_is_used() {
        let p = source();
        let mut s = settings();
        s.protected_action = Action::Move;
        s.protected_destination = ProtectedDestination::Input;
        assert_eq!(plan(&p, &s, 100, 50, true, true, None), Ok(Plan::Keep));
        s.protected_destination = ProtectedDestination::Custom;
        assert_eq!(
            plan(&p, &s, 100, 50, true, true, None),
            Ok(Plan::Move(
                p.parent()
                    .unwrap()
                    .join("_Protected")
                    .join("image [original].png")
            ))
        );
    }
    #[test]
    fn jpeg_archive_protection_uses_normal_action_unless_explicitly_reviewed() {
        let p = source().with_extension("JPG");
        let s = settings();
        assert!(matches!(
            plan(&p, &s, 100, 50, true, true, None),
            Ok(Plan::Move(_))
        ));
        assert_eq!(
            plan(&p, &s, 100, 50, true, true, Some(Action::Archive)),
            Ok(Plan::RequiresOtherAction(Action::Archive))
        );
    }
    #[test]
    fn refuses_unsafe_paths_and_names_without_io() {
        let p = source();
        let mut s = settings();
        s.original_subfolder = "../escape";
        assert!(plan(&p, &s, 100, 50, true, false, None).is_err());
        s.original_subfolder = "CON";
        assert!(plan(&p, &s, 100, 50, true, false, None).is_err());
        assert!(plan(
            Path::new("relative.png"),
            &settings(),
            100,
            50,
            true,
            false,
            None
        )
        .is_err());
    }
}
