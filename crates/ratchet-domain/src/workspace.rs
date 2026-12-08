//! The Workspace record (SPEC §5).

use crate::vocab::string_enum;

string_enum! {
    WorkspaceKind {
        GitRepo = "git_repo",
        Folder = "folder",
        Research = "research",
        Conversation = "conversation",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    pub kind: WorkspaceKind,
    pub active_room_id: Option<String>,
    /// Stored verbatim (reference ISO-8601 text), see [`crate::Timestamp`].
    pub created_at: String,
}
