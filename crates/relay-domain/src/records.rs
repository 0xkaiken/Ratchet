//! Run, Artifact and event-log records (SPEC §5, §15, App. B.1).

use crate::vocab::{AgentRole, string_enum};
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
