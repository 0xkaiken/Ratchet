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
        /// The workspace's current Room.
        current_room: Option<RoomSummary>,
        /// Most recent tasks first.
        tasks: Vec<TaskRow>,
        /// The most recent task the machine has not closed.
        active: Option<Box<TaskView>>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoomSummary {
    pub id: String,
    pub name: String,
    /// `open` or `closed`.
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskRow {
    pub id: String,
    pub title: String,
    pub state: String,
    pub created_at: String,
}

/// One legal edge out of the current state with its missing evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EdgeGap {
    pub to_state: String,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TransitionView {
    pub from_state: String,
    pub to_state: String,
    pub sequence: Option<i64>,
    /// The transition event's stored ISO-8601 timestamp.
    pub at: String,
}

/// A task's machine position (reference `TaskView`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskView {
    pub task: TaskRow,
    pub last_transition: Option<TransitionView>,
    pub edges: Vec<EdgeGap>,
    pub pending_approval: bool,
    pub is_terminal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StageRun {
    /// Configured agent name recorded on the run.
    pub agent: String,
    pub run_id: String,
    pub status: String,
    pub output: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewView {
    pub disposition: String,
    pub review_artifact_id: Option<String>,
    pub fix_packet_artifact_id: Option<String>,
    pub finding_count: usize,
    pub reason_code: Option<String>,
}

/// The outcome of `build` / `continue` (reference `BuildOutcome` + view).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BuildReport {
    /// The latest implementation run, else the planning run.
    pub run: Option<StageRun>,
    pub observed_events: usize,
    pub diff_artifact_id: Option<String>,
    pub attempts: usize,
    pub prior_attempts: usize,
    pub resumed_from: Option<String>,
    pub review: Option<ReviewView>,
    pub stop: Option<String>,
    /// The escalation or signal diagnostic explaining a communication park.
    pub signal_escalation_id: Option<String>,
    pub view: TaskView,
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
