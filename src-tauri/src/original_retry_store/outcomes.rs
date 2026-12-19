//! Read-only overlays for saved results. Completion evidence never authorizes
//! an action and never rewrites the batch checkpoint or an archived queue.
use super::*;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Completion {
    version: u8,
    publication_id: String,
    file_id: String,
    identity: SourceIdentity,
    output: PathBuf,
    review: Value,
}

pub(crate) fn save_outcome(
    journal: &Path,
    file_id: &str,
    receipt: &CommitReceipt,
    completed: &RetryReview,
) -> io::Result<()> {
    let key = id(receipt)?;
    let path = directory(journal);
    let dir = LockedDirectory::open(&path)?;
    let mut review = serde_json::to_value(completed).map_err(io::Error::other)?;
    review["id"] = key.into();
    review["fileId"] = file_id.into();
    let evidence = Completion {
        version: 1,
        publication_id: key.into(),
        file_id: file_id.into(),
        identity: receipt.source_identity().clone(),
        output: receipt.destination.clone(),
        review,
    };
    write_sealed(dir, path, key, "outcome", &evidence)
}

#[derive(Default)]
pub(crate) struct Outcomes {
    directory: Option<LockedDirectory>,
    path: PathBuf,
    ids: HashSet<String>,
}
impl Outcomes {
    pub(super) fn completes(&self, key: &str, proof: &Authenticated) -> bool {
        let Ok(saved) = self.read(key) else {
            return false;
        };
        let record = &proof.0;
        saved.version == 1
            && saved.publication_id == key
            && saved.file_id == record.file_id
            && saved.identity == record.original
            && saved.output == record.output
            && saved.review["id"] == key
            && saved.review["fileId"] == record.file_id
            && saved.review["sourcePath"] == serde_json::json!(record.source)
            && saved.review["outputPath"] == serde_json::json!(record.output)
            && match &record.action {
                Action::Move { destination, .. } => {
                    saved.review["status"] == "moved"
                        && saved.review["destinationPath"] == serde_json::json!(destination)
                }
                Action::Delete => saved.review["status"] == "deleted",
                Action::Recycle => saved.review["status"] == "recycled",
            }
    }
    pub fn open(journal: &Path) -> Self {
        let path = directory(journal);
        let Ok(dir) = LockedDirectory::open(&path) else {
            return Self::default();
        };
        let Ok(items) = fs::read_dir(&path) else {
            return Self::default();
        };
        let ids = items
            .take(100_000)
            .filter_map(|entry| {
                let name = entry.ok()?.file_name();
                let key = name.to_str()?.strip_suffix(".outcome")?;
                canonical(key).then(|| key.to_owned())
            })
            .collect();
        Self {
            directory: Some(dir),
            path,
            ids,
        }
    }
    fn read(&self, key: &str) -> io::Result<Completion> {
        let dir = self.directory.as_ref().ok_or_else(invalid)?;
        let mut bytes = Vec::new();
        dir.read_locked(&self.path.join(format!("{key}.outcome")))?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.is_empty() || bytes.len() as u64 > LIMIT {
            return Err(invalid());
        }
        serde_json::from_slice(&protection::open(bytes)?).map_err(|_| invalid())
    }
    pub fn reconcile(&self, file_id: &str, identity: Option<&Value>, mut result: Value) -> Value {
        let Some(key) = result["publicationId"]
            .as_str()
            .filter(|id| self.ids.contains(*id))
        else {
            return result;
        };
        let Ok(saved) = self.read(key) else {
            return result;
        };
        if saved.version == 1
            && saved.publication_id == key
            && saved.file_id == file_id
            && result["status"] == "success"
            && saved.output.to_str() == result["outputPath"].as_str()
            && identity.is_some_and(|value| {
                serde_json::from_value::<SourceIdentity>(value.clone())
                    .is_ok_and(|i| i == saved.identity)
            })
            && saved.review["id"] == key
            && saved.review["fileId"] == file_id
            && saved.review["outputPath"] == result["outputPath"]
            && matches!(
                saved.review["status"].as_str(),
                Some("moved" | "deleted" | "recycled")
            )
        {
            result["originalAction"] = saved.review["status"].clone();
            result["original"] = saved.review;
        }
        result
    }
}
