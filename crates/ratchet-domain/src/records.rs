//! Run, Artifact and event-log records (SPEC §5, §15, App. B.1).

use crate::vocab::{
    Action, AgentRole, ApprovalStatus, EvidenceKind, MessageType, TaskState, string_enum,
};
use crate::{Timestamp, new_id};

string_enum! {
    RunStatus {
        Running = "running",
        Succeeded = "succeeded",
        Failed = "failed",
        Cancelled = "cancelled",
    }
}

string_enum! {
    ArtifactKind {
        Plan = "plan",
        Diff = "diff",
        Report = "report",
        TestResult = "test_result",
        Proposal = "proposal",
        ReviewFinding = "review_finding",
        FixPacket = "fix_packet",
        RunInput = "run_input",
        RunOutput = "run_output",
        Other = "other",
    }
}

string_enum! {
    /// System event vocabulary (App. A.2), disjoint from `MessageType`.
    EventType {
        TaskCreated = "task_created",
        StateTransitioned = "state_transitioned",
        AgentRunStarted = "agent_run_started",
        AgentRunFinished = "agent_run_finished",
        MessageSent = "message_sent",
        ArtifactCreated = "artifact_created",
        EvidenceRecorded = "evidence_recorded",
        ToolRequested = "tool_requested",
        ToolCompleted = "tool_completed",
        ApprovalRequested = "approval_requested",
        ApprovalGranted = "approval_granted",
        ApprovalRejected = "approval_rejected",
        DecisionProposed = "decision_proposed",
        DecisionAccepted = "decision_accepted",
        DecisionRejected = "decision_rejected",
        DecisionSuperseded = "decision_superseded",
        MessageDelivered = "message_delivered",
        MessageDeliveryFallback = "message_delivery_fallback",
        RunSessionResumeRejected = "run_session_resume_rejected",
        BuildRunDispatched = "build_run_dispatched",
        ProtocolOutcomeRecorded = "protocol_outcome_recorded",
        RoomCreated = "room_created",
        RoomResumed = "room_resumed",
        RoomClosed = "room_closed",
        RoomSeatBound = "room_seat_bound",
        RoomPlanFrozen = "room_plan_frozen",
        RoomPlanRevised = "room_plan_revised",
        FindingRecorded = "finding_recorded",
    }
}

/// One execution of one agent (reference `Run`). Columns in field order.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub id: String,
    pub task_id: Option<String>,
    pub agent: String,
    pub role: AgentRole,
    pub model: Option<String>,
    pub status: RunStatus,
    pub input_size: Option<i64>,
    pub output_size: Option<i64>,
    pub cost_usd: Option<f64>,
    pub resolved_model: Option<String>,
    pub adapter_version: Option<String>,
    pub backend: Option<String>,
    pub external_session_ref: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
}

impl Run {
    pub fn started(
        agent: &str,
        role: AgentRole,
        model: Option<String>,
        task_id: Option<String>,
    ) -> Run {
        Run {
            id: new_id(),
            task_id,
            agent: agent.to_owned(),
            role,
            model,
            status: RunStatus::Running,
            input_size: None,
            output_size: None,
            cost_usd: None,
            resolved_model: None,
            adapter_version: None,
            backend: None,
            external_session_ref: None,
            started_at: Timestamp::now().to_string(),
            ended_at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub id: String,
    pub task_id: Option<String>,
    pub room_id: Option<String>,
    pub run_id: Option<String>,
    pub kind: ArtifactKind,
    pub content_ref: Option<String>,
    pub content: Option<String>,
    pub created_at: String,
}

impl Artifact {
    pub fn for_run(kind: ArtifactKind, run_id: &str, content: &str) -> Artifact {
        Artifact {
            id: new_id(),
            task_id: None,
            room_id: None,
            run_id: Some(run_id.to_owned()),
            kind,
            content_ref: None,
            content: Some(content.to_owned()),
            created_at: Timestamp::now().to_string(),
        }
    }
}

/// Append-only system event (reference `EventLogEntry`); `sequence` is
/// assigned by the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventLogEntry {
    pub sequence: Option<i64>,
    pub stage_key: Option<String>,
    pub room_id: Option<String>,
    pub task_id: Option<String>,
    pub sender: Option<String>,
    pub recipient: Option<String>,
    pub kind: EventType,
    pub content: String,
    pub references: Vec<String>,
    pub created_at: String,
}

impl EventLogEntry {
    pub fn new(
        kind: EventType,
        content: impl Into<String>,
        references: Vec<String>,
    ) -> EventLogEntry {
        EventLogEntry {
            sequence: None,
            stage_key: None,
            room_id: None,
            task_id: None,
            sender: None,
            recipient: None,
            kind,
            content: content.into(),
            references,
            created_at: Timestamp::now().to_string(),
        }
    }
}

/// A bounded unit of work whose lifecycle Ratchet owns (SPEC §5/§6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub state: TaskState,
    pub room_id: Option<String>,
    pub workspace_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl Task {
    pub fn created(title: &str) -> Task {
        let now = Timestamp::now().to_string();
        Task {
            id: new_id(),
            title: title.to_owned(),
            state: TaskState::Created,
            room_id: None,
            workspace_id: None,
            created_at: now.clone(),
            updated_at: now,
        }
    }
}

/// Provenance-backed proof (App. A.1). Immutable once recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceRecord {
    pub id: String,
    pub kind: EvidenceKind,
    pub task_id: String,
    pub run_id: Option<String>,
    pub tool_run_id: Option<String>,
    pub artifact_id: Option<String>,
    pub produced_by: String,
    pub created_at: String,
}

impl EvidenceRecord {
    pub fn new(
        kind: EvidenceKind,
        task_id: &str,
        produced_by: impl Into<String>,
    ) -> EvidenceRecord {
        EvidenceRecord {
            id: new_id(),
            kind,
            task_id: task_id.to_owned(),
            run_id: None,
            tool_run_id: None,
            artifact_id: None,
            produced_by: produced_by.into(),
            created_at: Timestamp::now().to_string(),
        }
    }

    pub fn with_run(mut self, run_id: &str) -> Self {
        self.run_id = Some(run_id.to_owned());
        self
    }

    pub fn with_tool_run(mut self, tool_run_id: &str) -> Self {
        self.tool_run_id = Some(tool_run_id.to_owned());
        self
    }

    pub fn with_artifact(mut self, artifact_id: &str) -> Self {
        self.artifact_id = Some(artifact_id.to_owned());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub id: String,
    pub action: Action,
    pub requested_by: Option<String>,
    pub reason: Option<String>,
    pub status: ApprovalStatus,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    pub task_id: Option<String>,
    pub created_at: String,
}

/// First-class inter-agent communication record (SPEC §5/§9, App. D.5).
/// Append-only: every field is final at insert. `recipient` stores the
/// resolved logical agent; `recipient_role` keeps the original role address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: String,
    pub stage_key: Option<String>,
    pub sender: String,
    pub recipient: Option<String>,
    pub recipient_role: Option<String>,
    /// Authorship provenance: the Run that authored the message.
    pub run_id: Option<String>,
    pub reply_to_id: Option<String>,
    pub room_id: Option<String>,
    pub task_id: Option<String>,
    pub kind: MessageType,
    pub content: String,
    pub blocking: bool,
    pub references: Vec<String>,
    pub created_at: String,
}

impl Message {
    pub fn new(sender: &str, kind: MessageType, content: impl Into<String>) -> Message {
        Message {
            id: new_id(),
            stage_key: None,
            sender: sender.to_owned(),
            recipient: None,
            recipient_role: None,
            run_id: None,
            reply_to_id: None,
            room_id: None,
            task_id: None,
            kind,
            content: content.into(),
            blocking: false,
            references: Vec::new(),
            created_at: Timestamp::now().to_string(),
        }
    }
}

string_enum! {
    DecisionStatus {
        Proposed = "proposed",
        Accepted = "accepted",
        Rejected = "rejected",
        Superseded = "superseded",
    }
}

/// A decision emerging from discussion, with full provenance (SPEC §5/§16).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub id: String,
    pub statement: String,
    pub rationale: Option<String>,
    pub proposed_by: Option<String>,
    pub supported_by: Vec<String>,
    pub challenged_by: Vec<String>,
    pub verified_by: Option<String>,
    pub accepted_by: Option<String>,
    pub alternatives_considered: Vec<String>,
    pub primary_objection: Option<String>,
    pub status: DecisionStatus,
    pub room_id: Option<String>,
    pub task_id: Option<String>,
    pub references: Vec<String>,
    /// The canonical reply this decision was promoted from.
    pub source_reply_id: Option<String>,
    pub supersedes_decision_id: Option<String>,
    pub created_at: String,
}

impl Decision {
    pub fn new(statement: &str, status: DecisionStatus) -> Decision {
        Decision {
            id: new_id(),
            statement: statement.to_owned(),
            rationale: None,
            proposed_by: None,
            supported_by: Vec::new(),
            challenged_by: Vec::new(),
            verified_by: None,
            accepted_by: None,
            alternatives_considered: Vec::new(),
            primary_objection: None,
            status,
            room_id: None,
            task_id: None,
            references: Vec::new(),
            source_reply_id: None,
            supersedes_decision_id: None,
            created_at: Timestamp::now().to_string(),
        }
    }
}

/// One tool execution. `arguments_json` is the reference's Python
/// `json.dumps(dict)` text (insertion order, `", "`/`": "` separators).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRun {
    pub id: String,
    pub parent_run_id: Option<String>,
    pub tool: String,
    pub arguments_json: String,
    pub status: RunStatus,
    pub result_ref: Option<String>,
    pub error: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
}

/// One Room seat: an agent bound to a role (SPEC §8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomMember {
    pub agent: String,
    pub role: String,
    pub model: Option<String>,
}

string_enum! {
    RoomStatus { Open = "open", Closed = "closed" }
}

/// A long-lived shared AI work area (SPEC §5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    pub id: String,
    pub name: String,
    pub workspace_id: Option<String>,
    pub members: Vec<RoomMember>,
    pub active_task_id: Option<String>,
    pub status: RoomStatus,
    pub updated_at: String,
    pub closed_at: Option<String>,
    pub created_at: String,
}

/// One canonical Room-scoped review finding (App. D.3); append-only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub id: String,
    pub room_id: String,
    pub task_id: String,
    pub review_artifact_id: String,
    pub review_run_id: String,
    /// The reviewer's per-report finding id.
    pub source_finding_id: String,
    pub severity: String,
    pub title: String,
    pub description: String,
    pub requested_change: String,
    pub validation_expectation: String,
    /// `json.dumps` of the review location payload, if any.
    pub location_json: Option<String>,
    pub created_at: String,
}

pub const RUNNER_VERSION: &str = "ratchet.protocol.runner.v1";

/// Append-only protocol execution inputs; progress belongs to the
/// conversation ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolExecution {
    pub id: String,
    pub execution_key: String,
    pub room_id: Option<String>,
    pub task_id: Option<String>,
    pub topic: String,
    pub definition_snapshot: String,
    pub definition_digest: String,
    pub bindings_snapshot: String,
    pub runner_version: String,
    pub created_at: String,
}
