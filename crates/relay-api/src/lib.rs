//! Wire DTOs shared by the server, the CLI server mode and the desktop app
//! (TypeScript types are generated from here).

use serde::Serialize;

/// One configured agent as `init` and `status` report it. Never carries
/// secrets: `auth` is a presence statement only (SPEC App. B.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentRow {
    pub name: String,
    pub backend: String,
    pub adapter: String,
    /// Model, or `-`; harness agents with a `harness:` block append
    /// ` · grant:<grant|default>`.
    pub model_display: String,
    /// `configured`, `not configured` or `harness-owned auth`.
    pub auth: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkspaceSummary {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InitReport {
    /// The workspace root as the process sees it (its working directory).
    pub root: String,
    pub workspace: WorkspaceSummary,
    pub agents: Vec<AgentRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum StatusReport {
    NotInitialized,
    Ready {
        workspace: WorkspaceSummary,
        agents: Vec<AgentRow>,
    },
}

/// A run as `ask` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunSummary {
    pub id: String,
    pub status: String,
    pub input_size: Option<i64>,
    pub output_size: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AskReport {
    /// The configured agent name the user asked.
    pub provider: String,
    pub model: Option<String>,
    pub run: RunSummary,
    pub output: Option<String>,
    /// Sanitized failure text; the run is recorded as failed.
    pub error: Option<String>,
}
