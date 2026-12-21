//! Save selected queue entries without conversion. The native catalog supplies every path.
use super::*;
use crate::per_file_settings::Choices;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    file_ids: Vec<String>,
    #[serde(default)]
    color_interpretations: HashMap<String, Option<Color>>,
    #[serde(default)]
    encoding_overrides: HashMap<String, Option<EncodingOverride>>,
    #[serde(default)]
    exr_selections: HashMap<String, Option<ExrSelection>>,
    #[serde(default)]
    reviewed_source_identities: HashMap<String, Option<SourceIdentity>>,
    #[serde(default)]
    iff_alpha_associations: HashMap<String, Option<IffAlpha>>,
}

fn reviewed_choices(
    choices: &Choices,
    id: &str,
    path: &Path,
) -> Result<Option<StoredChoices>, String> {
    let stored = StoredChoices {
        version: 1,
        color: choices.colors.get(id).cloned().flatten(),
        encoding: choices.encoding.get(id).cloned().flatten(),
        selection: choices.selections.get(id).cloned().flatten(),
        reviewed_identity: choices.identities.get(id).cloned().flatten(),
        iff_alpha: choices.iff_alpha.get(id).cloned().flatten(),
    };
    if stored.color.is_none()
        && stored.encoding.is_none()
        && stored.selection.is_none()
        && stored.iff_alpha.is_none()
        && stored.reviewed_identity.is_none()
    {
        return Ok(None);
    }
    let ext = path.extension().and_then(|v| v.to_str()).unwrap_or("");
    let value = serde_json::to_value(&stored).map_err(|_| "Invalid per-file choices.")?;
    Ok(Some(StoredChoices::parse(&value, id, ext)?))
}

pub(crate) fn save_selected(
    root: &Path,
    catalog: &DropState,
    request: Request,
) -> Result<Saved, String> {
    save_with_hook(root, catalog, request, || {})
}

pub(super) fn save_with_hook(
    root: &Path,
    catalog: &DropState,
    request: Request,
    before_commit: impl FnOnce(),
) -> Result<Saved, String> {
    check_ids(&request.file_ids, false)?;
    let choices = Choices {
        colors: request.color_interpretations,
        encoding: request.encoding_overrides,
        selections: request.exr_selections,
        identities: request.reviewed_source_identities,
        iff_alpha: request.iff_alpha_associations,
    };
    choices.validate(&request.file_ids)?;
    // Reject stale/foreign IDs and malformed choices before reading any files.
    let mut resolved = Vec::with_capacity(request.file_ids.len());
    for id in request.file_ids {
        let (path, relative) = catalog.resolve_queue_entry(&id)?;
        let (bound_path, bound) = catalog.resolve_bound(&id)?;
        if path != bound_path || !crate::input_validation::is_supported(&path) {
            return Err("The source selection changed. Review the queue and try again.".into());
        }
        let reviewed = reviewed_choices(&choices, &id, &path)?;
        resolved.push((id, path, relative, bound, reviewed));
    }
    let cancel = AtomicBool::new(false);
    let mut pins = Vec::new();
    let mut added = Vec::new();
    let mut ids = Vec::new();
    let mut errors = Vec::new();
    for (id, path, relative, bound, reviewed) in resolved {
        let pin = ReadPin::capture_current(&path, &cancel);
        let pin = match pin {
            Ok(pin)
                if bound.as_ref().is_some_and(|v| v != pin.identity())
                    || reviewed
                        .as_ref()
                        .and_then(|v| v.reviewed_identity.as_ref())
                        .is_some_and(|v| v != pin.identity()) =>
            {
                errors.push(Issue {
                    file_id: id,
                    path: drop_intake::display_path(&path),
                    message: "Source changed. Review it again before saving.",
                });
                continue;
            }
            Ok(pin) => pin,
            Err(_) => {
                errors.push(Issue {
                    file_id: id,
                    path: drop_intake::display_path(&path),
                    message: "Source unavailable or in use. Check its location and try again.",
                });
                continue;
            }
        };
        added.push(Entry {
            id: uuid::Uuid::new_v4().to_string(),
            path,
            relative,
            identity: pin.identity().clone(),
            choices: reviewed,
        });
        ids.push(id);
        pins.push(pin);
    }
    before_commit();
    for (pin, (id, entry)) in pins.iter().zip(ids.iter().zip(&added)) {
        pin.assert_unchanged(&cancel)
            .map_err(|_| "Source changed while saving. The list was left untouched.")?;
        let (current, relative) = catalog.resolve_queue_entry(id)?;
        if current != entry.path || relative != entry.relative {
            return Err("The source selection changed. Review the queue and try again.".into());
        }
    }
    let saved = merge(root, added, ids, errors)?;
    drop(pins);
    Ok(saved)
}
