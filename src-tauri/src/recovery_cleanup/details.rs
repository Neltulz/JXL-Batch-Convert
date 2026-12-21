//! Display-only extraction. Referenced paths are never resolved or opened.
use super::{Entry, Reference};
use serde_json::Value;
use std::{
    fs::File,
    io::{self, Read, Seek},
};

#[derive(Default)]
pub(super) struct Details {
    pub entries: Vec<Entry>,
    pub warning: Option<&'static str>,
}

fn unavailable() -> Details {
    Details {
        entries: vec![],
        warning: Some("Record details are invalid, unavailable or too large to display."),
    }
}

fn references(value: &Value, entries: &mut Vec<Entry>) {
    if let Some(fields) = value.as_object() {
        for (key, value) in fields {
            let label = match key.as_str() {
                "source" | "sourcePath" | "source_path" => "Source",
                "output" | "outputPath" | "output_path" => "Output",
                "destination" | "destinationPath" | "destination_path" => "Destination",
                "staging" | "stage" | "stagingPath" | "staging_path" | "path" => "Staging",
                "previous_output_backup" | "previousOutputBackup" => "Backup",
                _ => continue,
            };
            if let Some(path) = value.as_str().filter(|s| !s.is_empty()) {
                entries.push(Entry {
                    path: path.into(),
                    state: Reference::Journal(label),
                });
            }
        }
    }
}

pub(super) fn read(file: &mut File, bytes: u64, queue: bool) -> io::Result<Details> {
    let limit = if queue { 64 * 1024 * 1024 } else { 1024 * 1024 };
    if bytes > limit {
        return Ok(unavailable());
    }
    file.rewind()?;
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data)?;
    let mut result = Details::default();
    if queue {
        let Ok(queue) = serde_json::from_slice::<crate::checkpoint::Checkpoint>(&data) else {
            return Ok(unavailable());
        };
        if queue.validate().is_err() {
            return Ok(unavailable());
        }
        for row in queue.files {
            let id = row["id"].as_str().unwrap();
            result.entries.push(Entry {
                path: row["path"].as_str().unwrap().to_owned(),
                state: Reference::Queue(queue.states[id]),
            });
            if let Some(record) = queue.results.get(id) {
                references(record, &mut result.entries);
            }
        }
    } else {
        let Ok(record) = serde_json::from_slice::<Value>(&data) else {
            return Ok(unavailable());
        };
        if !record.is_object() {
            return Ok(unavailable());
        }
        references(&record, &mut result.entries);
        references(&record["intent"], &mut result.entries);
    }
    Ok(result)
}
