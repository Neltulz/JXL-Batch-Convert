//! Bounded conversion-result JSON validation and create-only storage.
use serde::Deserialize;
use serde_json::Value;
use std::{
    io::{self, Write},
    path::Path,
};
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_TEXT: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Row {
    name: String,
    status: String,
    message: Option<String>,
    output_path: Option<String>,
    input_bytes: Option<f64>,
    output_bytes: Option<f64>,
    original: Option<Original>,
    review_issue: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Original {
    id: String,
    file_id: String,
    source_path: String,
    output_path: String,
    destination_path: Option<String>,
    staging_path: Option<String>,
    status: String,
    reasons: Vec<String>,
    message: String,
}
fn text(s: &str, max: usize) -> bool {
    s.encode_utf16().count() <= max
}
fn optional(s: &Option<String>, max: usize) -> bool {
    s.as_ref().is_none_or(|s| text(s, max))
}
fn budget(value: &Value, depth: usize, total: &mut usize) -> Result<(), &'static str> {
    if depth > 8 {
        return Err("Results are too deeply nested.");
    }
    *total = total.checked_add(16).ok_or("Results are too large.")?;
    if *total > MAX_TEXT {
        return Err("Results are too large.");
    }
    match value {
        Value::String(s) => {
            *total = total.checked_add(s.len()).ok_or("Results are too large.")?;
        }
        Value::Array(a) => {
            if a.len() > 10000 {
                return Err("Too many results.");
            }
            for v in a {
                budget(v, depth + 1, total)?;
            }
        }
        Value::Object(o) => {
            if o.len() > 16 {
                return Err("Invalid result fields.");
            }
            for (k, v) in o {
                *total = total.checked_add(k.len()).ok_or("Results are too large.")?;
                budget(v, depth + 1, total)?;
            }
        }
        _ => (),
    }
    if *total > MAX_TEXT {
        return Err("Results are too large.");
    }
    Ok(())
}
pub fn encode(value: Value) -> Result<Vec<u8>, &'static str> {
    if !value.is_array() {
        return Err("Invalid conversion results.");
    }
    budget(&value, 0, &mut 0)?;
    let rows: Vec<Row> =
        serde_json::from_value(value.clone()).map_err(|_| "Invalid conversion results.")?;
    for row in rows {
        if !text(&row.name, 32767)
            || !text(&row.status, 64)
            || !optional(&row.message, 131072)
            || !optional(&row.output_path, 32767)
            || [row.input_bytes, row.output_bytes]
                .into_iter()
                .flatten()
                .any(|v| !v.is_finite() || v < 0.0)
            || row.review_issue.as_deref().is_some_and(|v| {
                !matches!(
                    v,
                    "exr-missing-color"
                        | "exr-channels"
                        | "iff-unknown-color"
                        | "floating-point-bit-depth"
                        | "exr-lossless-effort"
                        | "source-changed"
                        | "output-uncertain"
                )
            })
        {
            return Err("Invalid conversion results.");
        }
        if let Some(o) = row.original {
            if uuid::Uuid::parse_str(&o.id).is_err()
                || uuid::Uuid::parse_str(&o.file_id).is_err()
                || o.source_path.is_empty()
                || o.output_path.is_empty()
                || !text(&o.source_path, 32767)
                || !text(&o.output_path, 32767)
                || !optional(&o.destination_path, 32767)
                || !optional(&o.staging_path, 32767)
                || !matches!(
                    o.status.as_str(),
                    "pending"
                        | "kept"
                        | "moved"
                        | "archived"
                        | "recycled"
                        | "deleted"
                        | "blocked"
                        | "failed"
                )
                || o.reasons.len() > 1000
                || o.reasons.iter().any(|s| !text(s, 32767))
                || !text(&o.message, 131072)
            {
                return Err("Invalid conversion results.");
            }
        }
    }
    let bytes = serde_json::to_vec_pretty(&value).map_err(|_| "Invalid conversion results.")?;
    if bytes.len() > MAX_BYTES {
        return Err("Results are too large.");
    }
    Ok(bytes)
}
/// Caller must obtain the path from a native save dialog. Never replaces files.
pub fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if !path.is_absolute() || path.file_name().is_none() || bytes.len() > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid export path or data",
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing export directory"))?;
    let directory = crate::output_commit::journal_io::LockedDirectory::open(parent)?;
    let mut file = directory.create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn validates_rows_and_never_overwrites_selected_file() {
        let value =
            json!([{"name":"photo.png","status":"success","inputBytes":12,"outputBytes":5}]);
        let bytes = encode(value.clone()).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), value);
        for bad in [
            json!({}),
            json!([{"name":"x","status":"ok","extra":1}]),
            json!([{"name":"x","status":"ok","inputBytes":-1}]),
            json!([{"name":"x","status":"ok","reviewIssue":"unexpected"}]),
        ] {
            assert!(encode(bad).is_err());
        }
        assert!(encode(json!([{"name":"x".repeat(32768),"status":"ok"}])).is_err());
        assert!(encode(json!(vec![json!({"name":"x","status":"ok"}); 10001])).is_err());
        let id = uuid::Uuid::new_v4().to_string();
        let with_original = json!([{"name":"x","status":"success","original":{"id":id,"fileId":id,"sourcePath":"C:/a.png","outputPath":"C:/a.jxl","status":"kept","reasons":["layers"],"message":"Original kept"}}]);
        assert_eq!(
            serde_json::from_slice::<Value>(&encode(with_original.clone()).unwrap()).unwrap(),
            with_original
        );
        let mut invalid = with_original;
        invalid[0]["original"]["status"] = json!("unexpected");
        assert!(encode(invalid).is_err());
        let root =
            std::env::temp_dir().join(format!("jxl-results-export-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("results.json");
        write_new(&path, &bytes).unwrap();
        assert!(write_new(&path, b"replacement").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    fn registered_with_explicit_capability() {
        let build = include_str!("../build.rs");
        let permissions = include_str!("../capabilities/default.json");
        let handlers = include_str!("lib.rs");
        assert!(build.contains("\"export_results\""));
        assert!(permissions.contains("\"allow-export-results\""));
        assert_eq!(
            handlers
                .matches("results_export_commands::export_results")
                .count(),
            4
        );
    }
}
