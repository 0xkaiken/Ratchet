//! The human plan freeze that binds execution (reference
//! `ratchet/core/room_freeze.py` and the freeze half of `room_records.py`,
//! P7.3; App. D.3).
//!
//! `ratchet room freeze` adopts a planner-authored Room discussion reply into
//! canonical Room state: a Room-scoped task, the frozen PLAN with honest
//! PLAN_PRODUCED evidence, the freeze record, the workspace context, the
//! durable build request and the transitions to IMPLEMENTING — all in one
//! transaction. A superseding freeze mints the next plan on the same task,
//! only at a quiescent ledger position. Every check runs before the
//! transaction for a fast refusal and again under the write lock.

use std::path::Path;

use ratchet_config::RatchetConfig;
use ratchet_domain::build_records::{BuildRequestRecord, RoomPlanFreeze};
use ratchet_domain::records::{
    Artifact, ArtifactKind, EventLogEntry, EventType, EvidenceRecord, Message, Room, Run,
    RunStatus, Task,
};
use ratchet_domain::vocab::{AgentRole, BackendType, EvidenceKind, MessageType, TaskState};
use ratchet_domain::{Timestamp, new_id, pytext};
use ratchet_store::records::{insert_artifact, insert_event};
use ratchet_store::{Store, StoreError, rooms, rows};
use rusqlite::Connection;

use crate::BuildError;
use crate::delivery::DELIVERY_SENDER;
use crate::ledger::{NextAction, derive_position};
use crate::room_graph::{GraphError, resolve_room_plan_chain};
use crate::room_records::ROOM_RECORDS_SENDER;
use crate::rooms::RoomError;

/// Why a freeze was refused; nothing was persisted.
#[derive(Debug, thiserror::Error)]
pub enum FreezeError {
    /// Reference `RoomRecordRefusal` (`code`, message).
    #[error("{message}")]
    Refusal { code: &'static str, message: String },
    /// The Room is closed (reference `ClosedRoomError`).
    #[error("{0}")]
    Closed(String),
    #[error("{0}")]
    Room(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

fn refuse<T>(code: &'static str, message: impl Into<String>) -> Result<T, FreezeError> {
    Err(FreezeError::Refusal {
        code,
        message: message.into(),
    })
}

fn require(condition: bool, code: &'static str, message: &str) -> Result<(), FreezeError> {
    if condition {
        Ok(())
    } else {
        refuse(code, message)
    }
}

fn open_room(conn: &Connection, room_id: &str) -> Result<Room, FreezeError> {
    crate::rooms::require_open_room(conn, room_id).map_err(|err| match err {
        RoomError::Closed(text) => FreezeError::Closed(text),
        RoomError::Store(err) => FreezeError::Store(err),
        other => FreezeError::Room(other.to_string()),
    })
}

/// The validated canonical planner reply a human freeze adopts.
#[derive(Debug, Clone)]
pub struct FrozenPlanSource {
    pub reply: Message,
    pub parent: Message,
    pub run: Run,
}

/// A delivery marker (initiation or P7.4 fallback) binds `parent` to `run`.
fn delivered_by(conn: &Connection, parent: &Message, run: &Run) -> Result<bool, StoreError> {
    let parent_ref = format!("message:{}", parent.id);
    let run_ref = format!("run:{}", run.id);
    let mut markers = rows::events_of_type(conn, EventType::MessageDelivered)?;
    markers.extend(rows::events_of_type(
        conn,
        EventType::MessageDeliveryFallback,
    )?);
    Ok(markers.iter().any(|m| {
        m.references.contains(&parent_ref)
            && m.references.contains(&run_ref)
            && m.sender.as_deref() == Some(DELIVERY_SENDER)
            && m.room_id == parent.room_id
    }))
}

/// Validate the canonical planner discussion reply a human may freeze.
pub fn resolve_freeze_source(
    conn: &Connection,
    room: &Room,
    message_id: &str,
) -> Result<FrozenPlanSource, FreezeError> {
    let Some(reply) = rows::load_message(conn, message_id)? else {
        return refuse(
            "unknown_source",
            format!("message '{message_id}' does not exist"),
        );
    };
    require(
        reply.room_id.as_deref() == Some(room.id.as_str()),
        "foreign_source",
        "the freeze source is not a message of this Room",
    )?;
    let Some(parent_id) = reply.reply_to_id.clone() else {
        return refuse(
            "not_a_reply",
            "the freeze source must be a canonical reply to a Room request",
        );
    };
    let Some(run_id) = reply.run_id.clone() else {
        return refuse(
            "no_authorship",
            "the freeze source reply has no authoring run",
        );
    };
    require(
        !reply.blocking,
        "blocking_source",
        "the freeze source reply must not block",
    )?;
    require(
        !reply.sender.contains(':'),
        "non_agent_source",
        "the freeze source must be authored by a logical agent",
    )?;
    let Some(parent) = rows::load_message(conn, &parent_id)? else {
        return refuse("missing_parent", "the freeze source reply has no parent");
    };
    require(
        parent.room_id.as_deref() == Some(room.id.as_str()),
        "foreign_parent",
        "the freeze source parent is not a message of this Room",
    )?;
    require(
        parent.task_id.is_none(),
        "task_scoped_parent",
        "the freeze source must come from Room discussion, not task-scoped signal traffic",
    )?;
    require(
        parent.recipient_role.as_deref() == Some(AgentRole::Planner.as_str()),
        "not_planner_request",
        "the freeze source must answer a request addressed to the planner seat",
    )?;
    require(
        parent.recipient.as_deref() == Some(reply.sender.as_str()),
        "sender_mismatch",
        "the freeze source reply was not authored by the addressed seat",
    )?;
    require(
        parent.kind == MessageType::ClarificationRequest,
        "not_discussion",
        "only a normal Planner discussion reply can be frozen (clarification_request -> clarification_response)",
    )?;
    require(
        reply.kind == MessageType::ClarificationResponse,
        "not_discussion_reply",
        "the freeze source must be a clarification_response reply",
    )?;
    let canonical: Vec<Message> = rows::replies_to(conn, &parent.id)?
        .into_iter()
        .filter(|c| {
            c.kind == MessageType::ClarificationResponse
                && parent.recipient.as_deref() == Some(c.sender.as_str())
                && c.recipient.as_deref() == Some(parent.sender.as_str())
                && !c.blocking
        })
        .collect();
    require(
        canonical.len() == 1 && canonical[0].id == reply.id,
        "not_canonical_reply",
        "the freeze source is not the canonical answer to its parent",
    )?;
    let Some(run) = rows::load_run(conn, &run_id)? else {
        return refuse(
            "missing_run",
            "the freeze source reply's run does not exist",
        );
    };
    require(
        run.agent == reply.sender,
        "run_mismatch",
        "the reply's run belongs to another agent",
    )?;
    require(
        run.role == AgentRole::Planner,
        "not_planner_run",
        "the reply's run did not speak as the planner",
    )?;
    require(
        run.status == RunStatus::Succeeded,
        "run_unsuccessful",
        "the reply's run did not succeed",
    )?;
    require(
        delivered_by(conn, &parent, &run)?,
        "unbound_delivery",
        "the parent Room message is not bound to the reply's run by a delivery marker",
    )?;
    Ok(FrozenPlanSource { reply, parent, run })
}

/// The freeze record already naming `source_message_id`, if any.
fn freeze_for_source(
    conn: &Connection,
    room_id: &str,
    source_message_id: &str,
) -> Result<Option<Artifact>, StoreError> {
    Ok(
        rows::artifacts_for_room_kind(conn, room_id, ArtifactKind::Report)?
            .into_iter()
            .find(|artifact| {
                let content = artifact.content.as_deref().unwrap_or_default();
                content.contains("\"ratchet.room.plan_freeze.v1\"")
                    && RoomPlanFreeze::decode(content)
                        .is_some_and(|f| f.source_message_id == source_message_id)
            }),
    )
}

/// The plan's first non-empty line, bounded — the frozen task title.
fn plan_first_line(content: &str) -> String {
    for line in pytext::splitlines(content) {
        let stripped = pytext::strip(pytext::strip(&line).trim_start_matches('#'));
        if !stripped.is_empty() {
            return pytext::prefix(stripped, 200);
        }
    }
    "frozen Room plan".to_owned()
}

/// Write grants an implementer needs (same contract as `ratchet build`).
const WRITE_GRANTS: [&str; 2] = ["workspace_write", "workspace_write_network"];

/// The Room's `@implementer` seat and its configured model, fail-closed.
pub fn resolve_implementer(
    config: &RatchetConfig,
    room: &Room,
) -> Result<(String, Option<String>), FreezeError> {
    let implementer = AgentRole::Implementer.as_str();
    let Some(seat) = room.members.iter().find(|m| m.role == implementer) else {
        return refuse(
            "no_implementer_seat",
            format!(
                "Room '{}' has no @{implementer} seat — bind one with 'ratchet room bind {} implementer <agent>'",
                room.name, room.name
            ),
        );
    };
    let agent_name = &seat.agent;
    let Some(agent) = config.agent(agent_name) else {
        return refuse(
            "unknown_implementer",
            format!(
                "Room seat @{implementer} references unknown agent '{agent_name}' — add it under agents: in ratchet.yaml or rebind the seat"
            ),
        );
    };
    if agent.backend != BackendType::Runner {
        return refuse(
            "implementer_backend",
            format!(
                "agent '{agent_name}' is not runner-backed — a Room freeze binds implementation and requires a runner implementer"
            ),
        );
    }
    let grant = agent.runner.as_ref().and_then(|h| h.grant);
    if let Some(grant) = grant
        && !WRITE_GRANTS.contains(&grant.as_str())
    {
        return refuse(
            "implementer_grant",
            format!(
                "agent '{agent_name}' cannot implement changes: configure at least 'workspace_write' (configured grant: {})",
                grant.as_str()
            ),
        );
    }
    Ok((
        agent_name.clone(),
        seat.model.clone().or_else(|| agent.model.clone()),
    ))
}

/// Effective-grant preflight on the constructed implementer: the adapter's
/// own resolution (profile grant, else its default) must be able to write.
pub fn require_implementer_write_grant(
    agent: &dyn ratchet_domain::agent::Agent,
    agent_name: &str,
) -> Result<(), FreezeError> {
    let Some(resolved) = agent.resolve_grant() else {
        return Ok(());
    };
    let kind = resolved.map_err(|err| FreezeError::Refusal {
        code: "implementer_grant",
        message: err.message,
    })?;
    if WRITE_GRANTS.contains(&kind.as_str()) {
        return Ok(());
    }
    refuse(
        "implementer_grant",
        format!(
            "agent '{agent_name}' cannot implement changes: the effective grant is '{}' — configure at least 'workspace_write' on the Room @implementer seat",
            kind.as_str()
        ),
    )
}

fn next_action_name(action: NextAction) -> &'static str {
    match action {
        NextAction::CollectContext => "collect_context",
        NextAction::Plan => "plan",
        NextAction::Advance => "advance",
        NextAction::Dispatch => "dispatch",
        NextAction::RecoverSignal => "recover_signal",
        NextAction::ResolveSignal => "resolve_signal",
        NextAction::Verify => "verify",
        NextAction::Review => "review",
        NextAction::Stop => "stop",
    }
}

/// Fail-closed supersession point: canonical tip and a quiescent dispatch.
fn require_quiescent_tip(
    conn: &Connection,
    room: &Room,
    task_id: &str,
    plan_artifact_id: &str,
) -> Result<(), FreezeError> {
    let chain = resolve_room_plan_chain(conn, &room.id, task_id).map_err(|err| match err {
        GraphError::Store(err) => FreezeError::Store(err),
        GraphError::Integrity(text) => FreezeError::Refusal {
            code: "ledger_inconsistent",
            message: text,
        },
    })?;
    require(
        chain.tip().is_some_and(|tip| tip.id == plan_artifact_id),
        "supersede_not_tip",
        &format!("plan '{plan_artifact_id}' is not the canonical tip of task '{task_id}'"),
    )?;
    let position = match derive_position(conn, task_id) {
        Ok(position) => position,
        Err(BuildError::Store(err)) => return Err(err.into()),
        Err(BuildError::Refusal { code, message }) => {
            return refuse(
                "ledger_refused",
                format!("{}: {message}", code.unwrap_or("refused")),
            );
        }
        Err(other) => return refuse("ledger_refused", other.to_string()),
    };
    require(
        position.task.state == TaskState::Implementing,
        "not_quiescent",
        &format!(
            "task '{task_id}' is at state '{}' — a superseding freeze requires a quiescent IMPLEMENTING position",
            position.task.state
        ),
    )?;
    let in_flight = position.in_flight_runs.len()
        + position.in_flight_delivery_runs.len()
        + position.in_flight_tool_runs.len();
    require(
        in_flight == 0,
        "not_quiescent",
        &format!("task '{task_id}' has {in_flight} in-flight run(s) — settle them first"),
    )?;
    require(
        position.pending_signal.is_none(),
        "not_quiescent",
        &format!("task '{task_id}' has an unresolved blocking signal — resolve it first"),
    )?;
    require(
        position.next_action == NextAction::Dispatch,
        "not_quiescent",
        &format!(
            "task '{task_id}' next action is '{}' — a superseding freeze requires a fresh dispatch position",
            next_action_name(position.next_action)
        ),
    )
}

/// A supersession target: a same-Room plan at its task's quiescent tip.
fn supersede_target(
    conn: &Connection,
    room: &Room,
    plan_artifact_id: &str,
) -> Result<(Artifact, Task), FreezeError> {
    let Some(target) = rows::load_artifact(conn, plan_artifact_id)? else {
        return refuse(
            "supersede_unknown",
            format!("plan '{plan_artifact_id}' does not exist"),
        );
    };
    require(
        target.kind == ArtifactKind::Plan && target.room_id.as_deref() == Some(room.id.as_str()),
        "supersede_foreign",
        &format!("plan '{plan_artifact_id}' is not a plan of this Room"),
    )?;
    let Some(task_id) = target.task_id.clone() else {
        return refuse(
            "supersede_foreign",
            format!("plan '{plan_artifact_id}' is not bound to a task"),
        );
    };
    let Some(task) = rows::load_task(conn, &task_id)? else {
        return refuse("supersede_unknown", "the plan's task does not exist");
    };
    require_quiescent_tip(conn, room, &task.id, &target.id)?;
    Ok((target, task))
}

/// One freeze request.
#[derive(Debug, Clone)]
pub struct FreezeRequest<'a> {
    pub source_message_id: &'a str,
    /// `human:<id>`.
    pub frozen_by: &'a str,
    pub root: &'a Path,
    pub title: Option<&'a str>,
    pub supersedes: Option<&'a str>,
    /// The resolved implementer model, pinned into the build request.
    pub implementer_model: Option<String>,
}

/// What one human freeze produced.
#[derive(Debug, Clone)]
pub struct RoomFreezeOutcome {
    pub room: Room,
    pub task: Task,
    pub plan_artifact: Artifact,
    pub freeze_record: Artifact,
    pub implementer: String,
    pub superseded_plan_artifact_id: Option<String>,
}

fn records_event(
    kind: EventType,
    room: &Room,
    task: &Task,
    content: String,
    references: Vec<String>,
) -> EventLogEntry {
    let mut entry = EventLogEntry::new(kind, content, references);
    entry.room_id = Some(room.id.clone());
    entry.task_id = Some(task.id.clone());
    entry.sender = Some(ROOM_RECORDS_SENDER.to_owned());
    entry
}

fn artifact(
    kind: ArtifactKind,
    room: &Room,
    task: &Task,
    run_id: Option<&str>,
    content: String,
) -> Artifact {
    Artifact {
        id: new_id(),
        task_id: Some(task.id.clone()),
        room_id: Some(room.id.clone()),
        run_id: run_id.map(str::to_owned),
        kind,
        content_ref: None,
        content: Some(content),
        created_at: Timestamp::now().to_string(),
    }
}

/// Freeze one planner-authored plan into canonical Room state.
pub fn freeze_room_plan(
    store: &mut Store,
    config: &RatchetConfig,
    room: &Room,
    request: &FreezeRequest<'_>,
) -> Result<RoomFreezeOutcome, FreezeError> {
    open_room(store.conn(), &room.id)?;
    let source = resolve_freeze_source(store.conn(), room, request.source_message_id)?;
    let already = |conn: &Connection| -> Result<(), FreezeError> {
        require(
            freeze_for_source(conn, &room.id, request.source_message_id)?.is_none(),
            "already_frozen",
            &format!(
                "message '{}' is already frozen in this Room",
                request.source_message_id
            ),
        )
    };
    already(store.conn())?;
    let (implementer, configured_model) = resolve_implementer(config, room)?;
    let model = request
        .implementer_model
        .clone()
        .or_else(|| configured_model.clone());

    let (task, superseded) = match request.supersedes {
        None => {
            let title = match request.title {
                Some(title) => {
                    let clean = pytext::strip(title);
                    require(
                        !clean.is_empty(),
                        "empty_title",
                        "the freeze title must not be blank",
                    )?;
                    pytext::prefix(clean, 200)
                }
                None => plan_first_line(&source.reply.content),
            };
            let mut task = Task::created(&title);
            task.room_id = Some(room.id.clone());
            task.workspace_id = room.workspace_id.clone();
            (task, None)
        }
        Some(target) => {
            let (target, task) = supersede_target(store.conn(), room, target)?;
            (task, Some(target.id))
        }
    };

    store.try_transaction(|conn| {
        // The fence, the seat, the source and the tip are re-derived under
        // the write lock: a serialized competitor never yields two
        // successors, a duplicate freeze, or a stale-seat writeback.
        let locked = open_room(conn, &room.id)?;
        let (locked_implementer, locked_model) = resolve_implementer(config, &locked)?;
        require(
            locked_implementer == implementer,
            "implementer_seat_changed",
            &format!(
                "@implementer was rebound from '{implementer}' to '{locked_implementer}' before the freeze took its write lock — re-run 'ratchet room freeze'"
            ),
        )?;
        require(
            locked_model == configured_model,
            "implementer_model_changed",
            "the @implementer model changed before the freeze took its write lock — re-run 'ratchet room freeze'",
        )?;
        already(conn)?;
        if let Some(target) = &superseded {
            require_quiescent_tip(conn, &locked, &task.id, target)?;
        } else {
            rows::insert_task(conn, &task)?;
        }

        let plan = artifact(
            ArtifactKind::Plan,
            &locked,
            &task,
            Some(&source.run.id),
            source.reply.content.clone(),
        );
        let freeze = RoomPlanFreeze {
            room_id: locked.id.clone(),
            task_id: task.id.clone(),
            plan_artifact_id: plan.id.clone(),
            supersedes_plan_artifact_id: superseded.clone(),
            source_message_id: source.reply.id.clone(),
            source_run_id: source.run.id.clone(),
            frozen_by: request.frozen_by.to_owned(),
        };
        let record = artifact(ArtifactKind::Report, &locked, &task, None, freeze.encode());
        insert_artifact(conn, &plan)?;
        insert_artifact(conn, &record)?;
        let evidence = EvidenceRecord::new(
            EvidenceKind::PlanProduced,
            &task.id,
            format!("agent:{}", source.run.agent),
        )
        .with_run(&source.run.id)
        .with_artifact(&plan.id);
        rows::record_evidence(conn, &evidence)?;
        insert_event(
            conn,
            &records_event(
                EventType::ArtifactCreated,
                &locked,
                &task,
                "canonical Room plan artifact frozen".to_owned(),
                vec![
                    format!("room:{}", locked.id),
                    format!("task:{}", task.id),
                    format!("artifact:{}", plan.id),
                ],
            ),
        )?;
        insert_event(
            conn,
            &records_event(
                EventType::EvidenceRecorded,
                &locked,
                &task,
                format!("{} recorded for task", EvidenceKind::PlanProduced.as_str()),
                vec![
                    format!("task:{}", task.id),
                    format!("run:{}", source.run.id),
                ],
            ),
        )?;

        let mut task = task.clone();
        let mut room = locked.clone();
        if superseded.is_none() {
            crate::build::mint_context_locked(conn, &task, request.root)?;
            crate::build::persist_build_request_locked(
                conn,
                &task,
                &BuildRequestRecord {
                    task_id: task.id.clone(),
                    prompt: if source.parent.sender.starts_with("human:") {
                        source.parent.content.clone()
                    } else {
                        source.reply.content.clone()
                    },
                    implementer: implementer.clone(),
                    model: model.clone(),
                },
            )?;
            for target in [
                TaskState::ContextReady,
                TaskState::PlanReady,
                TaskState::Implementing,
            ] {
                task = crate::build::advance_bare_locked(conn, &task, target)?;
            }
            room.active_task_id = Some(task.id.clone());
            room.updated_at = Timestamp::now().to_string();
            rooms::update_room(conn, &room)?;
        }
        let mut references = vec![
            format!("room:{}", room.id),
            format!("task:{}", task.id),
            format!("plan:{}", plan.id),
            format!("artifact:{}", record.id),
            format!("message:{}", source.reply.id),
            format!("run:{}", source.run.id),
        ];
        if let Some(target) = &superseded {
            references.push(format!("supersedes_plan:{target}"));
        }
        insert_event(
            conn,
            &records_event(
                EventType::RoomPlanFrozen,
                &room,
                &task,
                format!(
                    "plan frozen by {}: {}",
                    request.frozen_by,
                    plan_first_line(&source.reply.content)
                ),
                references,
            ),
        )?;
        Ok(RoomFreezeOutcome {
            room,
            task,
            plan_artifact: plan,
            freeze_record: record,
            implementer: implementer.clone(),
            superseded_plan_artifact_id: superseded.clone(),
        })
    })
}

impl From<BuildError> for FreezeError {
    fn from(err: BuildError) -> Self {
        match err {
            BuildError::Store(err) => FreezeError::Store(err),
            other => FreezeError::Room(other.to_string()),
        }
    }
}
