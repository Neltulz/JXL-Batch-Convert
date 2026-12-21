//! Bounded diagnostics formatting. Never accesses the clipboard.
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{self, Read},
    path::Path,
};
const MAX_INPUT: usize = 512 * 1024;
const MAX_OUTPUT: usize = 1024 * 1024;
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Short,
    Verbose,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    level: String,
    message: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    kind: Kind,
    #[serde(default)]
    issues_only: bool,
    entries: Vec<Entry>,
    error: Option<String>,
}
fn valid(s: &str, max: usize) -> bool {
    !s.contains('\0') && s.encode_utf16().count() <= max
}
fn redacted(input: &str) -> String {
    input
        .lines()
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            if [
                "password",
                "authorization",
                "api_key",
                "api-key",
                "secret",
                "token",
                "cookie",
            ]
            .iter()
            .any(|word| lower.contains(word))
            {
                return "[redacted sensitive line]".to_owned();
            }
            line.to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}
pub struct CheckpointInfo {
    pub status: &'static str,
    pub counts: BTreeMap<String, usize>,
    pub failure_reasons: BTreeMap<String, usize>,
    pub failed_files: Vec<String>,
    pub batch_settings: Option<Value>,
    pub per_file_settings: Vec<Value>,
}
/// Treat invalid/unreadable checkpoint contents as a status, never as trusted evidence.
pub fn inspect_checkpoint(directory: &Path) -> CheckpointInfo {
    let fallback = || CheckpointInfo {
        status: "unreadable",
        counts: BTreeMap::new(),
        failure_reasons: BTreeMap::new(),
        failed_files: Vec::new(),
        batch_settings: None,
        per_file_settings: Vec::new(),
    };
    let path = directory.join("batch-queue.json");
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return CheckpointInfo {
                status: "none",
                counts: BTreeMap::new(),
                failure_reasons: BTreeMap::new(),
                failed_files: Vec::new(),
                batch_settings: None,
                per_file_settings: Vec::new(),
            }
        }
        Err(_) => return fallback(),
        Ok(m) if !m.is_file() || m.file_type().is_symlink() || m.len() > 16 * 1024 * 1024 => {
            return fallback()
        }
        Ok(_) => (),
    }
    let Ok(dir) = crate::output_commit::journal_io::LockedDirectory::open(directory) else {
        return fallback();
    };
    let Ok(file) = dir.read_locked(&path) else {
        return fallback();
    };
    let mut bytes = Vec::new();
    if file
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > 16 * 1024 * 1024
    {
        return fallback();
    }
    let Ok(checkpoint) = serde_json::from_slice::<crate::checkpoint::Checkpoint>(&bytes) else {
        return fallback();
    };
    if checkpoint.validate().is_err() {
        return fallback();
    }
    let mut counts = BTreeMap::new();
    for state in checkpoint.states.values() {
        let key = match state {
            crate::checkpoint::QueueState::Pending => "pending",
            crate::checkpoint::QueueState::Active => "active",
            crate::checkpoint::QueueState::Finished => "finished",
            crate::checkpoint::QueueState::Succeeded => "succeeded",
            crate::checkpoint::QueueState::Failed => "failed",
            crate::checkpoint::QueueState::Skipped => "skipped",
        };
        *counts.entry(key.to_owned()).or_insert(0) += 1;
    }
    let mut failure_reasons = BTreeMap::new();
    for result in checkpoint.results.values() {
        if result.get("status").and_then(Value::as_str) != Some("error") {
            continue;
        }
        if let Some(reason) = result
            .get("message")
            .and_then(Value::as_str)
            .and_then(crate::batch_adapter::safe_unsupported_message)
        {
            *failure_reasons.entry(reason.to_owned()).or_insert(0) += 1;
        }
    }
    let failed_files = checkpoint
        .files
        .iter()
        .filter_map(|file| {
            let id = file.get("id")?.as_str()?;
            let result = checkpoint.results.get(id)?;
            if result.get("status")?.as_str()? != "error" {
                return None;
            }
            let source = file
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let output = file
                .get("plannedOutput")
                .and_then(Value::as_str)
                .unwrap_or("not planned");
            let reason = result
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("not recorded");
            Some(format!(
                "Source: {}\nPlanned output: {}\nReason: {}",
                redacted(source),
                redacted(output),
                redacted(reason)
            ))
        })
        .take(200)
        .collect();
    let per_file_settings = checkpoint
        .files
        .iter()
        .filter_map(|file| {
            let choices = file.get("reviewedChoices")?;
            Some(serde_json::json!({
                "source": file.get("path"),
                "choices": choices,
            }))
        })
        .collect();
    CheckpointInfo {
        status: "valid",
        counts,
        failure_reasons,
        failed_files,
        batch_settings: Some(checkpoint.settings),
        per_file_settings,
    }
}
pub fn format(
    request: Request,
    version: &str,
    settings: &Value,
    checkpoint: &CheckpointInfo,
) -> Result<String, &'static str> {
    if request.entries.len() > 200
        || !valid(version, 64)
        || request.error.as_ref().is_some_and(|v| !valid(v, 4000))
    {
        return Err("Invalid diagnostics request.");
    }
    let mut size = request.error.as_ref().map_or(0, String::len);
    for e in &request.entries {
        if !valid(&e.level, 32) || !valid(&e.message, 4000) {
            return Err("Invalid diagnostics request.");
        }
        size = size
            .checked_add(e.level.len() + e.message.len())
            .ok_or("Diagnostics too large.")?;
        if size > MAX_INPUT {
            return Err("Diagnostics too large.");
        }
    }
    let mut lines = vec![
        format!(
            "JXL Batch Convert {} — {}",
            version,
            match request.kind {
                Kind::Short => "short log",
                Kind::Verbose => "verbose diagnostics",
            }
        ),
        format!("Checkpoint: {}", checkpoint.status),
    ];
    if let Some(error) = request.error {
        lines.push(format!("Application error: {}", redacted(&error)));
    }
    lines.push(String::new());
    lines.push("Recent conversion log:".into());
    let limit = match request.kind {
        Kind::Short => 25,
        Kind::Verbose => 200,
    };
    let filtered: Vec<_> = request
        .entries
        .iter()
        .filter(|e| {
            !request.issues_only
                || matches!(
                    e.level.as_str(),
                    "error" | "warning" | "warn" | "needs-review"
                )
        })
        .collect();
    if filtered.is_empty() {
        lines.push(
            if request.issues_only {
                "(no warnings or errors in this session)"
            } else {
                "(no entries in this session)"
            }
            .into(),
        );
    }
    for entry in filtered.iter().skip(filtered.len().saturating_sub(limit)) {
        lines.push(format!(
            "[{}] {}",
            redacted(&entry.level),
            redacted(&entry.message)
        ));
    }
    if matches!(request.kind, Kind::Verbose) {
        if !checkpoint.failed_files.is_empty() {
            lines.push(String::new());
            lines.push("Recorded failed files (up to 200):".into());
            lines.extend(checkpoint.failed_files.iter().cloned());
        }
        lines.extend([
            String::new(),
            format!(
                "System: {} {}",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
            format!(
                "Checkpoint states: {}",
                serde_json::to_string(&checkpoint.counts)
                    .map_err(|_| "Invalid checkpoint status.")?
            ),
            format!(
                "Recorded failure reasons: {}",
                serde_json::to_string(&checkpoint.failure_reasons)
                    .map_err(|_| "Invalid checkpoint failures.")?
            ),
            match &checkpoint.batch_settings {
                Some(batch_settings) => format!("Recorded batch settings: {batch_settings}"),
                None => "Recorded batch settings: unavailable (no valid checkpoint)".into(),
            },
            format!(
                "Recorded per-file settings: {}",
                Value::Array(checkpoint.per_file_settings.clone())
            ),
            format!("Current settings (may differ from the recorded batch): {settings}"),
            "Main-process errors: not recorded by this build.".into(),
        ]);
    }
    let report = lines.join("\n");
    if report.len() > MAX_OUTPUT {
        return Err("Diagnostics too large.");
    }
    Ok(report)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn verbose_distinguishes_batch_settings_and_overrides_from_current_settings() {
        let req: Request = serde_json::from_value(json!({"kind":"verbose","entries":[]})).unwrap();
        let checkpoint = CheckpointInfo {
            status: "valid",
            counts: BTreeMap::new(),
            failure_reasons: BTreeMap::new(),
            failed_files: Vec::new(),
            batch_settings: Some(json!({"originalAction":"move", "originalSubfolder":"originals"})),
            per_file_settings: vec![
                json!({"source":"image.png","choices":{"encoding":{"effort":4}}}),
            ],
        };
        let report = format(
            req,
            "1",
            &json!({"originalAction":"keep", "outputDir":"C:/images"}),
            &checkpoint,
        )
        .unwrap();
        assert!(report.contains(
            r#"Recorded batch settings: {"originalAction":"move","originalSubfolder":"originals"}"#
        ));
        assert!(report.contains(r#""effort":4"#));
        assert!(report.contains(r#"Current settings (may differ from the recorded batch): {"originalAction":"keep","outputDir":"C:/images"}"#));
    }
    #[test]
    fn filters_limits_and_redacts_without_clipboard_access() {
        let req:Request=serde_json::from_value(json!({"kind":"verbose","issuesOnly":true,"entries":[{"level":"info","message":"skip"},{"level":"error","message":"failed C:\\Users\\person\\photo.jpg"},{"level":"warning","message":"token=secret"}]})).unwrap();
        let report = format(
            req,
            "0.2.15",
            &json!({"distance":1.5,"cjxlPath":"C:\\private\\tool.exe"}),
            &CheckpointInfo {
                status: "valid",
                counts: BTreeMap::new(),
                failure_reasons: BTreeMap::new(),
                failed_files: Vec::new(),
                batch_settings: None,
                per_file_settings: Vec::new(),
            },
        )
        .unwrap();
        assert!(report.contains("C:\\Users\\person\\photo.jpg"));
        assert!(!report.contains("token=secret"));
        assert!(report.contains("private"));
        assert!(!report.contains("skip"));
        assert!(report.contains("distance"));
        let req: Request = serde_json::from_value(
            json!({"kind":"short","entries":[{"level":"error","message":"x".repeat(4001)}]}),
        )
        .unwrap();
        assert!(format(
            req,
            "0.2.15",
            &json!({}),
            &CheckpointInfo {
                status: "none",
                counts: BTreeMap::new(),
                failure_reasons: BTreeMap::new(),
                failed_files: Vec::new(),
                batch_settings: None,
                per_file_settings: Vec::new(),
            }
        )
        .is_err());
        assert!(
            serde_json::from_value::<Request>(json!({"kind":"short","entries":[],"extra":1}))
                .is_err()
        );
    }
}
