//! The three paths of one workspace (SPEC §13, App. B.3).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceLayout {
    pub root: PathBuf,
    /// `.relay/profile.yaml` — regenerated discovery facts.
    pub profile_path: PathBuf,
    /// `relay.yaml` — user-editable, non-secret configuration.
    pub config_path: PathBuf,
    /// `.relay/relay.sqlite3` — the canonical ledger.
    pub db_path: PathBuf,
}

impl WorkspaceLayout {
    pub fn new(root: &Path) -> WorkspaceLayout {
        let data_dir = root.join(".relay");
        WorkspaceLayout {
            root: root.to_path_buf(),
            profile_path: data_dir.join("profile.yaml"),
            config_path: root.join("relay.yaml"),
            db_path: data_dir.join("relay.sqlite3"),
        }
    }

    pub fn data_dir(&self) -> PathBuf {
        self.root.join(".relay")
    }
}
