//! Tracked-workspace scans and durable build baselines (reference
//! `ratchet/core/baseline.py`, P6.2/P6.3).
//!
//! One frozen tracked set is captured before the first implementation run so
//! every DIFF is cumulative. The snapshot is published crash-safely under
//! `.ratchet/baselines/<task_id>/` (staging → fsync → atomic rename) and the
//! ledger pin is written LAST by the caller; loading verifies the pin, the
//! manifest and every blob and fails closed.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use ratchet_domain::build_records::{BaselinePin, encode_manifest};
use ratchet_domain::difflib::{splitlines_keepends, unified_diff};
use ratchet_domain::json::{Json, parse_strict};
use ratchet_domain::review::is_workspace_rel_path;
use sha2::{Digest, Sha256};

const EXCLUDED_PARTS: [&str; 4] = [".git", ".ratchet", "node_modules", "__pycache__"];
const FILE_CAP_BYTES: u64 = 4 * 1024 * 1024;
const BINARY_SNIFF_BYTES: usize = 8000;

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// One tracked path: content identity, plus the bytes when within the cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedFile {
    pub sha256: String,
    pub content: Option<Vec<u8>>,
}

/// The frozen tracked-set contract for one build.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkspaceBaseline {
    pub files: BTreeMap<String, TrackedFile>,
    pub oversized_paths: BTreeSet<String>,
}

/// Every regular file under `root` (following file symlinks, never
/// descending into symlinked or excluded directories), as '/' paths.
fn walk(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut pending = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                if !EXCLUDED_PARTS.contains(&name.as_str()) {
                    pending.push((path, rel));
                }
                continue;
            }
            if EXCLUDED_PARTS.contains(&name.as_str()) {
                continue;
            }
            if path.is_file() {
                out.push((rel, path));
            }
        }
    }
    out
}

pub fn capture_baseline(root: &Path) -> WorkspaceBaseline {
    let mut baseline = WorkspaceBaseline::default();
    for (name, path) in walk(root) {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > FILE_CAP_BYTES {
            baseline.oversized_paths.insert(name);
            continue;
        }
        let Ok(content) = std::fs::read(&path) else {
            continue;
        };
        baseline.files.insert(
            name,
            TrackedFile {
                sha256: sha256_hex(&content),
                content: Some(content),
            },
        );
    }
    baseline
}

fn sha256_file(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut chunk = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&chunk[..n]);
    }
    Some(
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

/// The current tracked workspace under the baseline's membership contract.
pub fn tracked_workspace_files(
    root: &Path,
    baseline: &WorkspaceBaseline,
) -> BTreeMap<String, TrackedFile> {
    let mut files = BTreeMap::new();
    for (name, path) in walk(root) {
        if baseline.oversized_paths.contains(&name) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > FILE_CAP_BYTES {
            if !baseline.files.contains_key(&name) {
                continue; // post-baseline files stay bounded
            }
            if let Some(sha256) = sha256_file(&path) {
                files.insert(
                    name,
                    TrackedFile {
                        sha256,
                        content: None,
                    },
                );
            }
            continue;
        }
        let Ok(content) = std::fs::read(&path) else {
            continue;
        };
        files.insert(
            name,
            TrackedFile {
                sha256: sha256_hex(&content),
                content: Some(content),
            },
        );
    }
    files
}

/// Collision-safe identity of the tracked state (sorted `path\0sha\0`).
pub fn workspace_state_digest(files: &BTreeMap<String, TrackedFile>) -> String {
    let mut hasher = Sha256::new();
    for (name, file) in files {
        hasher.update(name.as_bytes());
        hasher.update([0u8]);
        hasher.update(file.sha256.as_bytes());
        hasher.update([0u8]);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn is_binary(content: Option<&Vec<u8>>) -> bool {
    content.is_some_and(|c| c[..c.len().min(BINARY_SNIFF_BYTES)].contains(&0))
}

/// Human-readable cumulative diff between two tracked snapshots.
pub fn render_workspace_diff(
    baseline: &BTreeMap<String, TrackedFile>,
    current: &BTreeMap<String, TrackedFile>,
) -> String {
    let mut changed: BTreeSet<&String> = BTreeSet::new();
    for (name, before) in baseline {
        if current.get(name) != Some(before) {
            changed.insert(name);
        }
    }
    for name in current.keys() {
        if !baseline.contains_key(name) {
            changed.insert(name);
        }
    }
    let mut lines: Vec<String> = Vec::new();
    for name in changed {
        let before = baseline.get(name);
        let after = current.get(name);
        let before_bytes = before.and_then(|f| f.content.as_ref());
        let after_bytes = after.and_then(|f| f.content.as_ref());
        if is_binary(before_bytes) || is_binary(after_bytes) {
            lines.push(format!("Binary files {name} differ"));
            continue;
        }
        if after.is_some_and(|f| f.content.is_none()) {
            lines.push(format!("oversized file {name} differs"));
            continue;
        }
        let text = |b: Option<&Vec<u8>>| {
            b.map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default()
        };
        let before_lines = splitlines_keepends(&text(before_bytes));
        let after_lines = splitlines_keepends(&text(after_bytes));
        lines.push(match (before, after) {
            (None, _) => format!("new file: {name}"),
            (_, None) => format!("deleted file: {name}"),
            _ => format!("modified: {name}"),
        });
        for line in unified_diff(
            &before_lines,
            &after_lines,
            &format!("a/{name}"),
            &format!("b/{name}"),
        ) {
            lines.push(line.trim_end_matches('\n').to_owned());
        }
    }
    lines.join("\n")
}

// ---------------------------------------------------------------------------
// Durable snapshot
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineIntegrityError {
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for BaselineIntegrityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

pub fn baseline_dir(root: &Path, task_id: &str) -> PathBuf {
    root.join(".ratchet").join("baselines").join(task_id)
}

fn write_durable(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(match path.extension() {
        Some(ext) => format!("{}.tmp", ext.to_string_lossy()),
        None => "tmp".to_owned(),
    });
    {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(unix)]
fn fsync_dir(path: &Path) {
    if let Ok(dir) = std::fs::File::open(path) {
        let _ = dir.sync_all();
    }
}

#[cfg(not(unix))]
fn fsync_dir(_path: &Path) {}

/// Publish the durable snapshot and return the pin for the ledger. Only
/// called while no pin exists and no attempt has been dispatched.
pub fn persist_baseline(
    root: &Path,
    task_id: &str,
    baseline: &WorkspaceBaseline,
) -> std::io::Result<BaselinePin> {
    let base = root.join(".ratchet").join("baselines");
    let final_dir = baseline_dir(root, task_id);
    let staging = base.join(format!("{task_id}.staging"));
    if final_dir.exists() {
        std::fs::remove_dir_all(&final_dir)?;
    }
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    let blobs = staging.join("blobs");
    std::fs::create_dir_all(&blobs)?;
    for file in baseline.files.values() {
        let blob = blobs.join(&file.sha256);
        if blob.exists() {
            continue;
        }
        let content = file
            .content
            .as_ref()
            .ok_or_else(|| std::io::Error::other("baseline member has no resident content"))?;
        write_durable(&blob, content)?;
    }
    let files: Vec<(String, String)> = baseline
        .files
        .iter()
        .map(|(n, f)| (n.clone(), f.sha256.clone()))
        .collect();
    let oversized: Vec<String> = baseline.oversized_paths.iter().cloned().collect();
    let manifest = encode_manifest(task_id, &files, &oversized);
    write_durable(&staging.join("manifest.json"), manifest.as_bytes())?;
    fsync_dir(&staging);
    std::fs::rename(&staging, &final_dir)?;
    fsync_dir(&base);
    Ok(BaselinePin {
        task_id: task_id.to_owned(),
        manifest_digest: sha256_hex(manifest.as_bytes()),
        file_count: files.len(),
        oversized_count: oversized.len(),
    })
}

fn integrity(code: &'static str, message: String) -> BaselineIntegrityError {
    BaselineIntegrityError { code, message }
}

/// Verify a pinned snapshot and rebuild the tracked-set contract.
pub fn load_baseline(
    root: &Path,
    task_id: &str,
    pin: &BaselinePin,
) -> Result<WorkspaceBaseline, BaselineIntegrityError> {
    let dir = baseline_dir(root, task_id);
    let bytes = std::fs::read(dir.join("manifest.json")).map_err(|_| {
        integrity(
            "manifest_missing",
            format!("baseline manifest missing for task '{task_id}'"),
        )
    })?;
    if sha256_hex(&bytes) != pin.manifest_digest {
        return Err(integrity(
            "manifest_digest_mismatch",
            format!("baseline manifest digest drifted from the ledger pin for task '{task_id}'"),
        ));
    }
    let invalid = || {
        integrity(
            "manifest_invalid",
            format!("baseline manifest is invalid for task '{task_id}'"),
        )
    };
    let text = String::from_utf8(bytes).map_err(|_| invalid())?;
    let value = parse_strict(&text, 64).map_err(|_| invalid())?;
    if value.get("schema_version").and_then(Json::as_str)
        != Some("ratchet.build.baseline.manifest.v1")
    {
        return Err(invalid());
    }
    let Some(Json::Object(entries)) = value.get("files") else {
        return Err(invalid());
    };
    let mut files: Vec<(String, String)> = Vec::new();
    for (path, digest) in entries {
        let digest = digest.as_str().ok_or_else(invalid)?;
        if !is_workspace_rel_path(path)
            || digest.len() != 64
            || !digest.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
        {
            return Err(invalid());
        }
        files.push((path.clone(), digest.to_owned()));
    }
    let oversized: Vec<String> = match value.get("oversized_paths") {
        None => Vec::new(),
        Some(Json::Array(items)) => items
            .iter()
            .map(|i| i.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or_else(invalid)?,
        Some(_) => return Err(invalid()),
    };
    let manifest_task = value
        .get("task_id")
        .and_then(Json::as_str)
        .ok_or_else(invalid)?;
    if value.canonical() != text {
        return Err(integrity(
            "manifest_invalid",
            format!("baseline manifest is not in canonical encoding for task '{task_id}'"),
        ));
    }
    if manifest_task != task_id {
        return Err(integrity(
            "manifest_invalid",
            "baseline manifest names a different task".to_owned(),
        ));
    }
    if files.len() != pin.file_count || oversized.len() != pin.oversized_count {
        return Err(integrity(
            "count_mismatch",
            format!("baseline member counts drift from the pin for '{task_id}'"),
        ));
    }
    let mut baseline = WorkspaceBaseline {
        files: BTreeMap::new(),
        oversized_paths: oversized.into_iter().collect(),
    };
    files.sort();
    for (name, sha) in files {
        let blob = std::fs::read(dir.join("blobs").join(&sha)).map_err(|_| {
            integrity(
                "blob_missing",
                format!("baseline blob '{}...' missing for '{name}'", &sha[..12]),
            )
        })?;
        if sha256_hex(&blob) != sha {
            return Err(integrity(
                "blob_digest_mismatch",
                format!("baseline blob for '{name}' is corrupt"),
            ));
        }
        baseline.files.insert(
            name,
            TrackedFile {
                sha256: sha,
                content: Some(blob),
            },
        );
    }
    Ok(baseline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_persist_load_round_trip_and_diff() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("a.txt"), "one\ntwo\n").expect("write");
        std::fs::create_dir_all(root.join(".git")).expect("git dir");
        std::fs::write(root.join(".git").join("HEAD"), "x").expect("write");
        let baseline = capture_baseline(root);
        assert_eq!(baseline.files.keys().collect::<Vec<_>>(), vec!["a.txt"]);

        let pin = persist_baseline(root, "task", &baseline).expect("persist");
        assert_eq!(load_baseline(root, "task", &pin).expect("load"), baseline);

        std::fs::write(root.join("a.txt"), "one\n2\n").expect("write");
        std::fs::write(root.join("b.txt"), "new\n").expect("write");
        let current = tracked_workspace_files(root, &baseline);
        assert_eq!(
            render_workspace_diff(&baseline.files, &current),
            "modified: a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n one\n-two\n+2\nnew file: b.txt\n--- a/b.txt\n+++ b/b.txt\n@@ -0,0 +1 @@\n+new"
        );

        let tampered = BaselinePin {
            manifest_digest: "0".repeat(64),
            ..pin
        };
        assert_eq!(
            load_baseline(root, "task", &tampered)
                .expect_err("tamper")
                .code,
            "manifest_digest_mismatch"
        );
    }
}
