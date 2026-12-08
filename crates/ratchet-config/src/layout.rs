//! The three paths of one workspace (SPEC §13, App. B.3).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceLayout {
    pub root: PathBuf,
    /// `.ratchet/profile.yaml` — regenerated discovery facts.
    pub profile_path: PathBuf,
    /// `ratchet.yaml` — user-editable, non-secret configuration.
    pub config_path: PathBuf,
    /// `.ratchet/ratchet.sqlite3` — the canonical ledger.
    pub db_path: PathBuf,
}

impl WorkspaceLayout {
    pub fn new(root: &Path) -> WorkspaceLayout {
        let data_dir = root.join(".ratchet");
        WorkspaceLayout {
            root: root.to_path_buf(),
            profile_path: data_dir.join("profile.yaml"),
            config_path: root.join("ratchet.yaml"),
            db_path: data_dir.join("ratchet.sqlite3"),
        }
    }

    pub fn data_dir(&self) -> PathBuf {
        self.root.join(".ratchet")
    }
}
