//! Ledger-derived build position (reference `ratchet/core/build_ledger.py`,
//! P6.3/P6.4). `ratchet build` and `ratchet continue` share one stage driver;
//! this is its read model. Every fact comes from durable records — dispatch
//! markers, delivery markers, run rows, messages, artifacts, evidence and
//! event order — never from guesses.
//!
//! * a run is build-owned iff exactly one well-formed
//!   `BUILD_RUN_DISPATCHED` marker names it;
//! * same-attempt continuation runs must carry the full causal chain —
//!   the previous run's latest blocking signal and its canonical reply;
//! * signal deliveries are bound by `MESSAGE_DELIVERED`; a task run bound
//!   by neither marker refuses `unattributed_runs`.
//!
//! * a Room-bound task's chain may root in, and be superseded by, human
//!   plan freezes (P7.3), each bound to the planner's Room discussion reply.

use std::collections::{BTreeMap, HashMap};

use ratchet_domain::build_records::{BaselinePin, BuildRequestRecord, RoomPlanFreeze};
use ratchet_domain::records::{
    Artifact, ArtifactKind, DecisionStatus, EventLogEntry, EventType, EvidenceRecord, Message, Run,
    RunStatus, Task, ToolRun,
};
use ratchet_domain::review::decode_fix_packet;
use ratchet_domain::signal::{PlanRevision, check_signal_legal, is_signal_message_type};
use ratchet_domain::vocab::{AgentRole, EvidenceKind, MessageType, TaskState};
use ratchet_store::rows;
use rusqlite::Connection;

use crate::BuildError;
use crate::bus::canonical_replies;
use crate::delivery::DELIVERY_SENDER;
use crate::signals::{
    InvalidSignal, OpenSignal, invalid_signal_for_run_output, signal_diagnostic_for_run,
    signal_for_run_output,
};

pub const BUILD_SENDER: &str = "ratchet:build";

fn refuse<T>(code: &'static str, message: String) -> Result<T, BuildError> {
    Err(BuildError::Refusal {
        code: Some(code),
        message,
    })
}

fn inconsistent<T>(message: String) -> Result<T, BuildError> {
    refuse("ledger_inconsistent", message)
}

/// Python's f-string form of a `(str, Enum)` member: `Class.MEMBER`.
fn py_enum(class: &str, value: &str) -> String {
    format!("{class}.{}", value.to_uppercase())
}

fn is_impl_stage(stage: &str) -> bool {
    stage == "implement" || stage == "fix"
}

/// The `BUILD_RUN_DISPATCHED` binding marker committed in a run's Tx1.
/// `continuation` carries `(signal_message_id, reply_message_id)` for a
/// same-attempt continuation dispatch.
pub fn dispatch_marker(
    task_id: &str,
    run_id: &str,
    stage: &str,
    attempt: Option<usize>,
    continuation: Option<(&str, &str)>,
) -> EventLogEntry {
    let mut references = vec![
        format!("task:{task_id}"),
        format!("run:{run_id}"),
        format!("build_stage:{stage}"),
    ];
    if is_impl_stage(stage)
        && let Some(attempt) = attempt
    {
        references.push(format!("build_attempt:{attempt}"));
    }
    if let Some((message_id, reply_id)) = continuation {
        references.push(format!("build_continuation:{message_id}"));
        references.push(format!("signal_reply:{reply_id}"));
    }
    let mut entry = EventLogEntry::new(
        EventType::BuildRunDispatched,
        format!("build stage '{stage}' dispatched as run {run_id}"),
        references,
    );
    entry.task_id = Some(task_id.to_owned());
    entry.sender = Some(BUILD_SENDER.to_owned());
    entry
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextAction {
    CollectContext,
    Plan,
    Advance,
    Dispatch,
    RecoverSignal,
    ResolveSignal,
    Verify,
    Review,
    Stop,
}

#[derive(Debug, Clone)]
pub struct AttemptRecords {
    pub run: Run,
    pub diff_artifact: Option<Artifact>,
    pub implementation_produced: Option<EvidenceRecord>,
    pub verification_tool_run: Option<ToolRun>,
    pub test_result_artifact: Option<Artifact>,
    pub tests_passed: Option<EvidenceRecord>,
    pub fix_packet: Option<Artifact>,
}

/// One signal exchange: the signal message and its canonical reply.
pub type Exchange = (Message, Option<Message>);

#[derive(Debug, Clone)]
pub struct BuildPosition {
    pub task: Task,
    pub request: BuildRequestRecord,
    pub baseline_pin: Option<BaselinePin>,
    pub plan_artifact: Option<Artifact>,
    pub plan_run: Option<Run>,
    pub impl_runs: Vec<Run>,
    /// Attempt number of each impl run; continuation runs repeat it.
    pub impl_attempts: Vec<usize>,
    pub latest_records: Option<AttemptRecords>,
    pub pending_input: Option<Artifact>,
    /// The latest no-diff impl/review run's blocking signal state.
    pub pending_signal: Option<OpenSignal>,
    /// The last bound run's intended-invalid signal whose diagnostic is
    /// missing.
    pub invalid_signal: Option<InvalidSignal>,
    /// Signal exchanges of the current attempt (or review streak).
    pub exchanges: Vec<Exchange>,
    pub in_flight_runs: Vec<Run>,
    /// RUNNING delivery runs serving an open signal of this task.
    pub in_flight_delivery_runs: Vec<Run>,
    pub in_flight_tool_runs: Vec<ToolRun>,
    pub next_action: NextAction,
    pub advance_target: Option<TaskState>,
    pub needs_baseline_capture: bool,
    pub last_diff_artifact_id: Option<String>,
    pub last_review_artifact_id: Option<String>,
    pub last_fix_packet_artifact_id: Option<String>,
}

impl BuildPosition {
    /// Build attempts across all invocations; continuations do not count.
    pub fn attempts(&self) -> usize {
        self.impl_attempts.last().copied().unwrap_or(0)
    }

    /// Cumulative fix attempts — the `budget.max_fix_loops` currency.
    pub fn fix_runs_used(&self) -> usize {
        self.attempts().saturating_sub(1)
    }
}

/// The task's single REPORT artifact containing `schema` (or a refusal).
fn single_report(
    conn: &Connection,
    task_id: &str,
    schema: &str,
) -> Result<Option<Artifact>, BuildError> {
    let matching: Vec<Artifact> =
        rows::artifacts_for_task_kind(conn, task_id, ArtifactKind::Report)?
            .into_iter()
            .filter(|a| a.content.as_deref().is_some_and(|c| c.contains(schema)))
            .collect();
    if matching.len() > 1 {
        return inconsistent(format!("task '{task_id}' has multiple '{schema}' records"));
    }
    Ok(matching.into_iter().next())
}

fn pending_input(records: Option<&AttemptRecords>) -> Option<Artifact> {
    let records = records?;
    if let Some(tool_run) = &records.verification_tool_run
        && tool_run.status == RunStatus::Failed
        && tool_run.result_ref.is_some()
        && records.test_result_artifact.is_some()
    {
        return records.test_result_artifact.clone();
    }
    records.fix_packet.clone()
}

struct Marker {
    stage: String,
    seq: i64,
    attempt: Option<usize>,
    continuation: Option<(String, String)>,
}

fn ref_values<'a>(entry: &'a EventLogEntry, prefix: &str) -> Vec<&'a str> {
    entry
        .references
        .iter()
        .filter_map(|r| r.strip_prefix(prefix))
        .collect()
}

/// Fail-closed check that a repeated dispatch continues the preceding
/// run's latest blocking signal with its canonical reply.
fn validate_continuation(
    conn: &Connection,
    task_id: &str,
    continuation: Option<&(String, String)>,
    predecessor: &str,
) -> Result<(), BuildError> {
    let Some((message_id, reply_id)) = continuation else {
        return inconsistent(format!(
            "run '{predecessor}' was followed by a same-attempt run without continuation provenance"
        ));
    };
    let message = rows::load_message(conn, message_id)?;
    let authored = rows::blocking_messages_by_run(conn, task_id, predecessor)?;
    let names_latest = message.as_ref().is_some_and(|m| {
        m.task_id.as_deref() == Some(task_id)
            && m.blocking
            && matches!(
                m.kind,
                MessageType::ClarificationRequest | MessageType::Challenge | MessageType::Proposal
            )
            && m.run_id.as_deref() == Some(predecessor)
            && authored.last().is_some_and(|last| last.id == m.id)
    });
    let Some(message) = message.filter(|_| names_latest) else {
        return inconsistent(format!(
            "continuation ref 'message:{message_id}' does not name the latest blocking signal authored by run '{predecessor}'"
        ));
    };
    let canonical = canonical_replies(conn, &message)?;
    if rows::load_message(conn, reply_id)?.is_none() || !canonical.iter().any(|r| &r.id == reply_id)
    {
        return inconsistent(format!(
            "continuation ref 'message:{reply_id}' is not a canonical answer to signal 'message:{message_id}'"
        ));
    }
    Ok(())
}

/// Fail-closed check that one plan revision edge binds the full causal
/// chain: signal → delivery run → canonical reply → decision → new PLAN →
/// PLAN_PRODUCED evidence.
fn validate_plan_revision(
    conn: &Connection,
    task_id: &str,
    revision: &PlanRevision,
    tip: &Artifact,
    bound: &BTreeMap<String, Marker>,
    delivery_runs: &HashMap<String, Vec<String>>,
) -> Result<(), BuildError> {
    let fail = |detail: &str| -> Result<(), BuildError> {
        inconsistent(format!(
            "plan revision '{}': {detail}",
            revision.plan_artifact_id
        ))
    };
    let signal = rows::load_message(conn, &revision.signal_message_id)?;
    let reply = rows::load_message(conn, &revision.reply_message_id)?;
    let decision = rows::load_decision(conn, &revision.decision_id)?;

    let Some(signal) = signal.filter(|s| s.task_id.as_deref() == Some(task_id)) else {
        return fail("signal missing or not task-scoped");
    };
    if !matches!(signal.kind, MessageType::Challenge | MessageType::Proposal) {
        return fail(&format!(
            "signal type '{}' is not challenge/proposal",
            py_enum("MessageType", signal.kind.as_str())
        ));
    }
    if !signal.blocking {
        return fail("signal is not blocking");
    }
    if signal.recipient_role.as_deref() != Some(AgentRole::Planner.as_str()) {
        return fail(&format!(
            "signal targets '{}', not planner",
            signal.recipient_role.as_deref().unwrap_or("None")
        ));
    }
    if !signal
        .run_id
        .as_ref()
        .is_some_and(|r| bound.contains_key(r))
    {
        return fail("signal author run is not a bound build-stage run");
    }

    let canonical = canonical_replies(conn, &signal)?;
    let Some(reply) = reply.filter(|r| canonical.len() == 1 && canonical[0].id == r.id) else {
        return fail("reply is not the canonical FINAL_POSITION answer");
    };
    if reply.kind != MessageType::FinalPosition {
        return fail(&format!(
            "reply type '{}' is not final_position",
            py_enum("MessageType", reply.kind.as_str())
        ));
    }
    let Some(reply_run) = reply.run_id.clone() else {
        return fail("reply has no authoring run");
    };
    if !delivery_runs
        .get(&signal.id)
        .is_some_and(|runs| runs.contains(&reply_run))
    {
        return fail("reply author run did not deliver the signal");
    }

    let Some(decision) = decision.filter(|d| d.task_id.as_deref() == Some(task_id)) else {
        return fail("decision missing or not task-scoped");
    };
    if decision.status != DecisionStatus::Accepted {
        return fail(&format!(
            "decision status '{}' is not accepted",
            py_enum("DecisionStatus", decision.status.as_str())
        ));
    }
    if decision.proposed_by.as_deref() != Some(signal.sender.as_str()) {
        return fail(&format!(
            "decision.proposed_by '{}' != signal sender '{}'",
            decision.proposed_by.as_deref().unwrap_or("None"),
            signal.sender
        ));
    }
    if decision.accepted_by.as_deref() != Some(reply.sender.as_str()) {
        return fail(&format!(
            "decision.accepted_by '{}' != reply sender '{}'",
            decision.accepted_by.as_deref().unwrap_or("None"),
            reply.sender
        ));
    }

    if revision.author_run_id != reply_run {
        return fail("author_run_id != reply.run_id");
    }
    if tip.id != revision.plan_artifact_id {
        return fail("plan_artifact_id does not name the traversed tip");
    }
    if tip.task_id.as_deref() != Some(task_id) {
        return fail("new plan artifact is not task-scoped");
    }
    if tip.run_id.as_deref() != Some(reply_run.as_str()) {
        return fail("new plan artifact not authored by the reply run");
    }
    let evidenced = rows::evidence_for_task(conn, task_id, Some(EvidenceKind::PlanProduced))?
        .iter()
        .any(|r| {
            r.artifact_id.as_deref() == Some(tip.id.as_str())
                && r.run_id.as_deref() == Some(reply_run.as_str())
        });
    if !evidenced {
        return fail(&format!(
            "no PLAN_PRODUCED evidence binds artifact '{}' to run '{reply_run}'",
            tip.id
        ));
    }
    Ok(())
}

/// Ledger-derived signal state for one run: its valid, legal, blocking
/// signal plus the latest message and canonical reply.
fn open_signal_for_run(
    conn: &Connection,
    task: &Task,
    run: &Run,
    stage: &str,
    attempt: Option<usize>,
) -> Result<Option<OpenSignal>, BuildError> {
    let Some(signal) = signal_for_run_output(conn, run)? else {
        return Ok(None);
    };
    if !signal.is_blocking() || check_signal_legal(&signal, run.role).is_err() {
        return Ok(None);
    }
    let message = rows::blocking_messages_by_run(conn, &task.id, &run.id)?
        .into_iter()
        .next_back();
    let mut reply = None;
    if let Some(message) = &message {
        let replies = canonical_replies(conn, message)?;
        if replies.len() > 1 {
            return inconsistent(format!(
                "signal message '{}' has multiple canonical replies",
                message.id
            ));
        }
        reply = replies.into_iter().next();
    }
    Ok(Some(OpenSignal {
        run: run.clone(),
        signal,
        stage: stage.to_owned(),
        attempt,
        message,
        reply,
    }))
}

/// Every blocking message authored by `run_ids`, paired with its reply.
fn exchanges_for_runs(
    conn: &Connection,
    task_id: &str,
    run_ids: &[&str],
) -> Result<Vec<Exchange>, BuildError> {
    let mut pairs = Vec::new();
    for run_id in run_ids {
        for message in rows::blocking_messages_by_run(conn, task_id, run_id)? {
            let replies = canonical_replies(conn, &message)?;
            if replies.len() > 1 {
                return inconsistent(format!(
                    "signal message '{}' has multiple canonical replies",
                    message.id
                ));
            }
            let reply = replies.into_iter().next();
            pairs.push((message, reply));
        }
    }
    Ok(pairs)
}

/// Decode the task's plan revision records (or refuse).
fn plan_revisions(
    reports: &[Artifact],
    task_id: &str,
) -> Result<Vec<(String, PlanRevision)>, BuildError> {
    let mut revisions = Vec::new();
    for artifact in reports {
        let content = artifact.content.as_deref().unwrap_or_default();
        if !content.contains("\"ratchet.plan_revision.v1\"") {
            continue;
        }
        let Some(revision) = PlanRevision::decode(content) else {
            return inconsistent(format!(
                "plan revision record '{}' is undecodable",
                artifact.id
            ));
        };
        if revision.task_id != task_id {
            return inconsistent(format!(
                "plan revision record '{}' names a different task",
                artifact.id
            ));
        }
        revisions.push((artifact.id.clone(), revision));
    }
    Ok(revisions)
}

/// Decode the task's human plan freeze records (P7.3): authoritative only
/// for the Room-bound task they name, and only when a human froze them.
fn plan_freezes(
    reports: &[Artifact],
    task: &Task,
) -> Result<Vec<(String, RoomPlanFreeze)>, BuildError> {
    let mut freezes = Vec::new();
    for artifact in reports {
        let content = artifact.content.as_deref().unwrap_or_default();
        if !content.contains("\"ratchet.room.plan_freeze.v1\"") {
            continue;
        }
        let Some(freeze) = RoomPlanFreeze::decode(content) else {
            return inconsistent(format!(
                "plan freeze record '{}' is undecodable",
                artifact.id
            ));
        };
        if freeze.task_id != task.id {
            return inconsistent(format!(
                "plan freeze record '{}' names a different task",
                artifact.id
            ));
        }
        if task.room_id.as_deref() != Some(freeze.room_id.as_str()) {
            return inconsistent(format!(
                "plan freeze record '{}' is not scoped to this task's Room",
                artifact.id
            ));
        }
        if !freeze.frozen_by.starts_with("human:") {
            return inconsistent(format!(
                "plan freeze record '{}' was not frozen by a human",
                artifact.id
            ));
        }
        freezes.push((artifact.id.clone(), freeze));
    }
    Ok(freezes)
}

/// A superseding human freeze edge must bind the whole causal chain:
/// planner discussion reply → its parent Room request → the delivery run
/// bound to that parent → the new PLAN → PLAN_PRODUCED evidence.
fn validate_plan_freeze(
    conn: &Connection,
    task_id: &str,
    freeze: &RoomPlanFreeze,
    tip: &Artifact,
) -> Result<(), BuildError> {
    let fail = |detail: &str| {
        inconsistent::<()>(format!(
            "plan freeze '{}': {detail}",
            freeze.plan_artifact_id
        ))
    };
    let reply = rows::load_message(conn, &freeze.source_message_id)?;
    let run = rows::load_run(conn, &freeze.source_run_id)?;
    let (Some(reply), Some(run)) = (reply, run) else {
        return fail("source reply or authoring run is missing");
    };
    if reply.room_id.as_deref() != Some(freeze.room_id.as_str())
        || reply.run_id.as_deref() != Some(freeze.source_run_id.as_str())
    {
        return fail("source reply contradicts the freeze record");
    }
    let Some(parent_id) = reply.reply_to_id.as_deref().filter(|_| !reply.blocking) else {
        return fail("source reply is not a non-blocking canonical answer");
    };
    let parent = rows::load_message(conn, parent_id)?;
    let canonical = parent.as_ref().is_some_and(|parent| {
        parent.room_id.as_deref() == Some(freeze.room_id.as_str())
            && parent.task_id.is_none()
            && parent.recipient_role.as_deref() == Some(AgentRole::Planner.as_str())
            && parent.recipient.as_deref() == Some(reply.sender.as_str())
            && parent.kind == MessageType::ClarificationRequest
            && reply.kind == MessageType::ClarificationResponse
    });
    let Some(parent) = parent.filter(|_| canonical) else {
        return fail("source reply is not a canonical planner discussion answer");
    };
    if run.agent != reply.sender
        || run.role != AgentRole::Planner
        || run.status != RunStatus::Succeeded
    {
        return fail("source run is not a successful planner run");
    }
    let parent_ref = format!("message:{}", parent.id);
    let run_ref = format!("run:{}", freeze.source_run_id);
    let bound = rows::events_of_type(conn, EventType::MessageDelivered)?
        .iter()
        .any(|marker| {
            marker.references.contains(&parent_ref)
                && marker.references.contains(&run_ref)
                && marker.sender.as_deref() == Some(DELIVERY_SENDER)
                && marker.room_id.as_deref() == Some(freeze.room_id.as_str())
        });
    if !bound {
        return fail("source parent is not delivery-bound to the freeze's run");
    }
    if tip.kind != ArtifactKind::Plan || tip.task_id.as_deref() != Some(task_id) {
        return fail("the frozen plan artifact is not this task's PLAN");
    }
    if tip.room_id.as_deref() != Some(freeze.room_id.as_str()) {
        return fail("the frozen plan artifact is not Room-scoped");
    }
    if tip.run_id.as_deref() != Some(freeze.source_run_id.as_str()) {
        return fail("the frozen plan artifact is not bound to the source run");
    }
    let producer = format!("agent:{}", run.agent);
    let produced = rows::evidence_for_task(conn, task_id, Some(EvidenceKind::PlanProduced))?
        .iter()
        .any(|record| {
            record.run_id.as_deref() == Some(freeze.source_run_id.as_str())
                && record.artifact_id.as_deref() == Some(tip.id.as_str())
                && record.produced_by == producer
        });
    if !produced {
        return fail("PLAN_PRODUCED evidence is missing or its producer is not the planner run");
    }
    Ok(())
}

pub fn derive_position(conn: &Connection, task_id: &str) -> Result<BuildPosition, BuildError> {
    let Some(task) = rows::load_task(conn, task_id)? else {
        return refuse("no_task", format!("task '{task_id}' does not exist"));
    };
    // --- build-run provenance ---------------------------------------------
    let mut bound: BTreeMap<String, Marker> = BTreeMap::new();
    for marker in rows::events_of_type_for_task(conn, EventType::BuildRunDispatched, &task.id)? {
        let seq = marker.sequence.unwrap_or(0);
        let run_refs = ref_values(&marker, "run:");
        let stage_refs = ref_values(&marker, "build_stage:");
        let attempt_refs = ref_values(&marker, "build_attempt:");
        let cont_refs = ref_values(&marker, "build_continuation:");
        let reply_refs = ref_values(&marker, "signal_reply:");
        let stage_ok = stage_refs.len() == 1
            && ["plan", "implement", "fix", "review"].contains(&stage_refs[0]);
        if run_refs.len() != 1
            || !stage_ok
            || attempt_refs.len() > 1
            || cont_refs.len() > 1
            || reply_refs.len() > 1
            || cont_refs.is_empty() != reply_refs.is_empty()
            || marker.sender.as_deref() != Some(BUILD_SENDER)
        {
            return inconsistent(format!("build dispatch marker seq={seq} is malformed"));
        }
        let attempt = match attempt_refs.first() {
            None => None,
            Some(text) if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) => {
                text.parse::<usize>().ok()
            }
            Some(_) => {
                return inconsistent(format!(
                    "build dispatch marker seq={seq} has a bad attempt ref"
                ));
            }
        };
        if attempt.is_none() == is_impl_stage(stage_refs[0]) {
            return inconsistent(format!(
                "build dispatch marker seq={seq} mismatches its stage"
            ));
        }
        let mut continuation = None;
        if !cont_refs.is_empty() {
            if stage_refs[0] == "plan" {
                return inconsistent(format!(
                    "build dispatch marker seq={seq} carries continuation refs on a plan stage"
                ));
            }
            continuation = Some((cont_refs[0].to_owned(), reply_refs[0].to_owned()));
        }
        if bound.contains_key(run_refs[0]) {
            return inconsistent(format!(
                "run '{}' carries two build dispatch markers",
                run_refs[0]
            ));
        }
        bound.insert(
            run_refs[0].to_owned(),
            Marker {
                stage: stage_refs[0].to_owned(),
                seq,
                attempt,
                continuation,
            },
        );
    }
    // Markers in dispatch (sequence) order.
    let mut by_seq: Vec<(&String, &Marker)> = bound.iter().collect();
    by_seq.sort_by_key(|(_, m)| m.seq);

    let mut delivered: Vec<String> = Vec::new();
    let mut delivery_runs: HashMap<String, Vec<String>> = HashMap::new();
    for entry in rows::events_of_type_for_task(conn, EventType::MessageDelivered, &task.id)? {
        let run_ids: Vec<String> = ref_values(&entry, "run:")
            .into_iter()
            .map(str::to_owned)
            .collect();
        delivered.extend(run_ids.iter().cloned());
        for message_id in ref_values(&entry, "message:") {
            delivery_runs
                .entry(message_id.to_owned())
                .or_default()
                .extend(run_ids.iter().cloned());
        }
    }

    let task_runs = rows::runs_for_task(conn, &task.id)?;
    let unattributed: Vec<&str> = task_runs
        .iter()
        .filter(|r| !bound.contains_key(&r.id) && !delivered.contains(&r.id))
        .map(|r| r.id.as_str())
        .collect();
    if !unattributed.is_empty() {
        return refuse(
            "unattributed_runs",
            format!(
                "task '{}' has task-scoped runs bound to neither build nor delivery provenance: {}",
                task.id,
                unattributed.join(", ")
            ),
        );
    }
    let mut bound_runs: HashMap<String, Run> = HashMap::new();
    for (run_id, _) in &by_seq {
        match rows::load_run(conn, run_id)? {
            Some(run) if run.task_id.as_deref() == Some(task.id.as_str()) => {
                bound_runs.insert((*run_id).clone(), run);
            }
            _ => {
                return inconsistent(format!(
                    "build dispatch marker names run '{run_id}' outside this task"
                ));
            }
        }
    }

    // --- durable build records ---------------------------------------------
    let Some(request_artifact) = single_report(conn, &task.id, "ratchet.build.request.v1")? else {
        return refuse(
            "no_request",
            format!(
                "task '{}' has no durable build request (ratchet.build.request.v1)",
                task.id
            ),
        );
    };
    let Some(request) =
        BuildRequestRecord::decode(request_artifact.content.as_deref().unwrap_or_default())
    else {
        return inconsistent(format!(
            "task '{}' has an undecodable 'ratchet.build.request.v1' record: ValidationError",
            task.id
        ));
    };
    if request.task_id != task.id {
        return inconsistent(format!(
            "task '{}' has a 'ratchet.build.request.v1' record naming a different task",
            task.id
        ));
    }
    let pin = match single_report(conn, &task.id, "ratchet.build.baseline.v1")? {
        None => None,
        Some(artifact) => {
            let Some(pin) = BaselinePin::decode(artifact.content.as_deref().unwrap_or_default())
            else {
                return inconsistent(format!(
                    "task '{}' has an undecodable 'ratchet.build.baseline.v1' record: ValidationError",
                    task.id
                ));
            };
            if pin.task_id != task.id {
                return inconsistent(format!(
                    "task '{}' has a 'ratchet.build.baseline.v1' record naming a different task",
                    task.id
                ));
            }
            Some(pin)
        }
    };

    let plans = rows::artifacts_for_task_kind(conn, &task.id, ArtifactKind::Plan)?;
    let reports = rows::artifacts_for_task_kind(conn, &task.id, ArtifactKind::Report)?;
    let revisions = plan_revisions(&reports, &task.id)?;
    let freezes = plan_freezes(&reports, &task)?;

    // --- plan revision chain: supersession is append-only -------------------
    let mut plan_artifact = None;
    let mut plan_run = None;
    if !plans.is_empty() {
        // Exactly one root: authored by a bound plan-stage run, or frozen by
        // a human from a planner's Room discussion reply (P7.3).
        let is_frozen_root = |plan: &Artifact| {
            freezes.iter().any(|(_, f)| {
                f.plan_artifact_id == plan.id && f.supersedes_plan_artifact_id.is_none()
            })
        };
        let roots: Vec<&Artifact> = plans
            .iter()
            .filter(|p| {
                p.run_id
                    .as_ref()
                    .and_then(|r| bound.get(r))
                    .is_some_and(|m| m.stage == "plan")
            })
            .chain(plans.iter().filter(|p| is_frozen_root(p)))
            .collect();
        if roots.len() != 1 {
            return inconsistent(format!(
                "task '{}' has {} root plan artifacts",
                task.id,
                roots.len()
            ));
        }
        let mut current = roots[0].clone();
        let mut seen = vec![current.id.clone()];
        let mut consumed: Vec<&str> = freezes
            .iter()
            .filter(|(_, f)| {
                f.plan_artifact_id == current.id && f.supersedes_plan_artifact_id.is_none()
            })
            .map(|(id, _)| id.as_str())
            .collect();
        loop {
            let successors: Vec<(&String, Edge<'_>)> = revisions
                .iter()
                .filter(|(_, r)| r.supersedes_plan_artifact_id == current.id)
                .map(|(id, r)| (id, Edge::Revision(r)))
                .chain(
                    freezes
                        .iter()
                        .filter(|(_, f)| {
                            f.supersedes_plan_artifact_id.as_deref() == Some(current.id.as_str())
                        })
                        .map(|(id, f)| (id, Edge::Freeze(f))),
                )
                .collect();
            if successors.len() > 1 {
                return inconsistent(format!(
                    "plan artifact '{}' is superseded twice",
                    current.id
                ));
            }
            let Some((revision_id, edge)) = successors.first() else {
                break;
            };
            let next_id = match edge {
                Edge::Revision(r) => &r.plan_artifact_id,
                Edge::Freeze(f) => &f.plan_artifact_id,
            };
            let tip = plans
                .iter()
                .find(|p| p.id == *next_id)
                .filter(|p| !seen.contains(&p.id));
            let Some(tip) = tip else {
                return inconsistent(format!("plan revision '{next_id}' is missing or cyclic"));
            };
            match edge {
                Edge::Revision(revision) => {
                    validate_plan_revision(conn, &task.id, revision, tip, &bound, &delivery_runs)?;
                }
                Edge::Freeze(freeze) => validate_plan_freeze(conn, &task.id, freeze, tip)?,
            }
            consumed.push(revision_id);
            current = tip.clone();
            seen.push(current.id.clone());
        }
        let leftover: Vec<&str> = plans
            .iter()
            .filter(|p| !seen.contains(&p.id))
            .map(|p| p.id.as_str())
            .collect();
        if !leftover.is_empty() {
            return inconsistent(format!(
                "task '{}' has plan artifacts outside the revision chain: {}",
                task.id,
                leftover.join(", ")
            ));
        }
        let orphans: Vec<&str> = revisions
            .iter()
            .filter(|(id, _)| !consumed.contains(&id.as_str()))
            .map(|(id, _)| id.as_str())
            .collect();
        if !orphans.is_empty() {
            return inconsistent(format!(
                "task '{}' has plan revision records outside the canonical chain: {}",
                task.id,
                orphans.join(", ")
            ));
        }
        let orphan_freezes: Vec<&str> = freezes
            .iter()
            .filter(|(id, _)| !consumed.contains(&id.as_str()))
            .map(|(id, _)| id.as_str())
            .collect();
        if !orphan_freezes.is_empty() {
            return inconsistent(format!(
                "task '{}' has plan freeze records outside the canonical chain: {}",
                task.id,
                orphan_freezes.join(", ")
            ));
        }
        let Some(run) = rows::load_run(conn, current.run_id.as_deref().unwrap_or_default())? else {
            return inconsistent(format!(
                "plan artifact '{}' has no resolvable author run",
                current.id
            ));
        };
        plan_artifact = Some(current);
        plan_run = Some(run);
    } else if !revisions.is_empty() || !freezes.is_empty() {
        return inconsistent(format!(
            "task '{}' has plan revision records but no plan artifacts",
            task.id
        ));
    }

    // --- implementation attempts (continuations repeat their number) --------
    let impl_markers: Vec<(&String, &Marker)> = by_seq
        .iter()
        .filter(|(_, m)| is_impl_stage(&m.stage))
        .copied()
        .collect();
    let mut impl_attempts: Vec<usize> = Vec::new();
    for (index, (run_id, marker)) in impl_markers.iter().enumerate() {
        let attempt = marker.attempt.unwrap_or(0);
        impl_attempts.push(attempt);
        if index == 0 {
            if attempt != 1 || marker.continuation.is_some() {
                return inconsistent(format!(
                    "first build attempt marker for run '{run_id}' is attempt {attempt} (expected 1, no continuation refs)"
                ));
            }
            continue;
        }
        let (previous_run, previous) = impl_markers[index - 1];
        let previous_attempt = previous.attempt.unwrap_or(0);
        if attempt == previous_attempt + 1 {
            if marker.continuation.is_some() {
                return inconsistent(format!(
                    "fresh attempt marker for run '{run_id}' carries continuation refs"
                ));
            }
        } else if attempt == previous_attempt {
            validate_continuation(conn, &task.id, marker.continuation.as_ref(), previous_run)?;
        } else {
            return inconsistent(format!(
                "build attempt marker for run '{run_id}' is out of order (expected {previous_attempt} or {}, found {attempt})",
                previous_attempt + 1
            ));
        }
    }
    let impl_runs: Vec<Run> = impl_markers
        .iter()
        .map(|(id, _)| bound_runs[*id].clone())
        .collect();
    let impl_seqs: Vec<i64> = impl_markers.iter().map(|(_, m)| m.seq).collect();
    // Index of the last run of each attempt group.
    let group_ends: Vec<usize> = (0..impl_markers.len())
        .filter(|&i| i + 1 == impl_markers.len() || impl_attempts[i + 1] != impl_attempts[i])
        .collect();

    // --- review-run streaks: repeats need continuation provenance -----------
    let mut streaks: Vec<Vec<&str>> = Vec::new();
    let mut streak: Vec<&str> = Vec::new();
    for (run_id, marker) in &by_seq {
        if is_impl_stage(&marker.stage) {
            if !streak.is_empty() {
                streaks.push(std::mem::take(&mut streak));
            }
            continue;
        }
        if marker.stage != "review" {
            continue;
        }
        if let Some(previous) = streak.last().copied() {
            match &marker.continuation {
                None => {
                    if !rows::blocking_messages_by_run(conn, &task.id, previous)?.is_empty() {
                        return inconsistent(format!(
                            "review run '{run_id}' repeats without continuation provenance although its predecessor authored a blocking signal"
                        ));
                    }
                }
                Some(continuation) => {
                    validate_continuation(conn, &task.id, Some(continuation), previous)?;
                }
            }
        } else if marker.continuation.is_some() {
            return inconsistent(format!(
                "first review run '{run_id}' carries continuation refs"
            ));
        }
        streak.push(run_id);
    }
    if !streak.is_empty() {
        streaks.push(streak);
    }

    // --- signal/message consistency: authored messages imply signals --------
    let signal_runs: Vec<(&String, &Marker)> = by_seq
        .iter()
        .filter(|(_, m)| is_impl_stage(&m.stage) || m.stage == "review")
        .copied()
        .collect();
    let last_bound = by_seq.last().map(|(id, _)| (*id).clone());
    let mut pending_invalid: Option<InvalidSignal> = None;
    let mut open_message_ids: Vec<String> = Vec::new();
    for (run_id, marker) in &signal_runs {
        let run = &bound_runs[*run_id];
        if let Some(code) = invalid_signal_for_run_output(conn, run)?
            && signal_diagnostic_for_run(conn, &task.id, &run.id)?.is_none()
        {
            if last_bound.as_deref() != Some(run.id.as_str()) {
                return inconsistent(format!(
                    "run '{}' emitted an intended-invalid stage signal without a diagnostic and is not the last bound run",
                    run.id
                ));
            }
            pending_invalid = Some(InvalidSignal {
                run: run.clone(),
                stage: marker.stage.clone(),
                code,
            });
        }
        let authored = rows::blocking_messages_by_run(conn, &task.id, &run.id)?;
        if authored.is_empty() {
            continue;
        }
        let Some(signal) = signal_for_run_output(conn, run)? else {
            return inconsistent(format!(
                "run '{}' authored blocking messages without a valid blocking stage signal",
                run.id
            ));
        };
        if let Err(code) = check_signal_legal(&signal, run.role) {
            return inconsistent(format!(
                "run '{}' authored blocking messages but its signal is illegal: {code}",
                run.id
            ));
        }
        for (index, message) in authored.iter().enumerate() {
            if message.kind != signal.message_type()
                || message.recipient_role.as_deref() != Some(signal.to_role.as_str())
            {
                return inconsistent(format!(
                    "message '{}' does not match its run's signal output",
                    message.id
                ));
            }
            if index > 0
                && !message
                    .references
                    .contains(&format!("message:{}", authored[index - 1].id))
            {
                return inconsistent(format!(
                    "signal retry '{}' does not reference the message it supersedes",
                    message.id
                ));
            }
        }
        if !signal.is_blocking() {
            return inconsistent(format!(
                "run '{}' authored blocking messages from a non-blocking signal",
                run.id
            ));
        }
        if !rows::artifacts_for_run_kind(conn, &run.id, ArtifactKind::Diff)?.is_empty() {
            return inconsistent(format!(
                "signal run '{}' also minted a DIFF artifact",
                run.id
            ));
        }
        debug_assert!(is_signal_message_type(signal.message_type()));
        for message in &authored {
            if canonical_replies(conn, message)?.is_empty() {
                open_message_ids.push(message.id.clone());
            }
        }
    }
    // Zombie delivery runs blocking an open signal are build-relevant.
    let open_delivery_runs: Vec<&String> = open_message_ids
        .iter()
        .filter_map(|id| delivery_runs.get(id))
        .flatten()
        .collect();
    let in_flight_delivery_runs: Vec<Run> = task_runs
        .iter()
        .filter(|r| r.status == RunStatus::Running && open_delivery_runs.contains(&&r.id))
        .cloned()
        .collect();

    if pin.is_none() && !impl_runs.is_empty() {
        return refuse(
            "no_baseline",
            format!(
                "task '{}' has {} build attempt(s) but no baseline pin — refusing to guess the pre-implementation tree",
                task.id,
                impl_runs.len()
            ),
        );
    }
    if matches!(
        task.state,
        TaskState::Created | TaskState::ContextReady | TaskState::PlanReady
    ) && !impl_runs.is_empty()
    {
        return inconsistent(format!(
            "task '{}' is {} but already has build attempts",
            task.id, task.state
        ));
    }

    // --- task-bound verification tool runs ------------------------------------
    let task_ref = format!("task:{}", task.id);
    let mut requested: Vec<(String, i64)> = Vec::new();
    for entry in rows::events_of_type(conn, EventType::ToolRequested)? {
        if !entry.references.contains(&task_ref) {
            continue;
        }
        for tool_run_id in ref_values(&entry, "tool_run:") {
            if requested.iter().any(|(id, _)| id == tool_run_id) {
                return inconsistent(format!(
                    "tool run '{tool_run_id}' was requested twice for task '{}'",
                    task.id
                ));
            }
            requested.push((tool_run_id.to_owned(), entry.sequence.unwrap_or(0)));
        }
    }
    let mut verifications: Vec<(i64, ToolRun)> = Vec::new();
    for (tool_run_id, seq) in &requested {
        let Some(row) = rows::load_tool_run(conn, tool_run_id)? else {
            return inconsistent(format!("requested tool run '{tool_run_id}' is missing"));
        };
        if row.tool == "verification" {
            verifications.push((*seq, row));
        }
    }
    let in_flight_runs: Vec<Run> = task_runs
        .iter()
        .filter(|r| bound.contains_key(&r.id) && r.status == RunStatus::Running)
        .cloned()
        .collect();
    let in_flight_tool_runs: Vec<ToolRun> = verifications
        .iter()
        .filter(|(_, t)| t.status == RunStatus::Running)
        .map(|(_, t)| t.clone())
        .collect();

    // --- fix packets pin the attempt they were minted against -----------------
    let mut packet_for: HashMap<String, Artifact> = HashMap::new();
    for artifact in rows::artifacts_for_task_kind(conn, &task.id, ArtifactKind::FixPacket)? {
        let packet = match decode_fix_packet(artifact.content.as_deref().unwrap_or_default()) {
            Ok(packet) => packet,
            Err(err) => {
                return inconsistent(format!(
                    "fix packet '{}' is undecodable: {}",
                    artifact.id, err.code
                ));
            }
        };
        let subject_run = packet.subject.implementation_run_id;
        if !bound
            .get(&subject_run)
            .is_some_and(|m| is_impl_stage(&m.stage))
        {
            return inconsistent(format!(
                "fix packet '{}' pins a run outside this build",
                artifact.id
            ));
        }
        if packet_for.contains_key(&subject_run) {
            return inconsistent(format!("two fix packets pin run '{subject_run}'"));
        }
        packet_for.insert(subject_run, artifact);
    }

    let mut produced: HashMap<String, EvidenceRecord> = HashMap::new();
    for record in
        rows::evidence_for_task(conn, &task.id, Some(EvidenceKind::ImplementationProduced))?
    {
        if let Some(run_id) = record.run_id.clone() {
            produced.insert(run_id, record);
        }
    }
    let mut passed: HashMap<String, EvidenceRecord> = HashMap::new();
    for record in rows::evidence_for_task(conn, &task.id, Some(EvidenceKind::TestsPassed))? {
        if let Some(tool_run_id) = record.tool_run_id.clone() {
            passed.insert(tool_run_id, record);
        }
    }

    let attempt_records = |index: usize| -> Result<AttemptRecords, BuildError> {
        let run = impl_runs[index].clone();
        let lower = impl_seqs[index];
        let upper = impl_seqs.get(index + 1).copied();
        let diffs = rows::artifacts_for_run_kind(conn, &run.id, ArtifactKind::Diff)?;
        if diffs.len() > 1 {
            return inconsistent(format!("run '{}' minted multiple DIFF artifacts", run.id));
        }
        let diff = diffs.into_iter().next();
        let produced_rec = produced.get(&run.id).cloned();
        if diff.is_none() != produced_rec.is_none() {
            return inconsistent(format!(
                "run '{}' has a DIFF artifact without matching IMPLEMENTATION_PRODUCED evidence (or vice versa)",
                run.id
            ));
        }
        let latest_tr = verifications
            .iter()
            .filter(|(seq, _)| lower < *seq && upper.is_none_or(|u| *seq < u))
            .max_by_key(|(seq, _)| *seq)
            .map(|(_, t)| t.clone());
        let mut test_result = None;
        if let Some(tool_run) = &latest_tr
            && let Some(result_ref) = &tool_run.result_ref
        {
            match rows::load_artifact(conn, result_ref)? {
                Some(result) if result.kind == ArtifactKind::TestResult => {
                    test_result = Some(result)
                }
                _ => {
                    return inconsistent(format!(
                        "verification tool run '{}' references a missing or non-TEST_RESULT artifact",
                        tool_run.id
                    ));
                }
            }
        }
        let tests_passed = latest_tr.as_ref().and_then(|t| passed.get(&t.id).cloned());
        if let Some(tool_run) = &latest_tr
            && tool_run.status == RunStatus::Succeeded
            && tests_passed.is_none()
        {
            return inconsistent(format!(
                "verification tool run '{}' succeeded without TESTS_PASSED",
                tool_run.id
            ));
        }
        Ok(AttemptRecords {
            fix_packet: packet_for.get(&run.id).cloned(),
            run,
            diff_artifact: diff,
            implementation_produced: produced_rec,
            verification_tool_run: latest_tr,
            test_result_artifact: test_result,
            tests_passed,
        })
    };

    let latest = match group_ends.last() {
        Some(&end) => Some(attempt_records(end)?),
        None => None,
    };
    let previous = match group_ends.len() {
        n if n >= 2 => Some(attempt_records(group_ends[n - 2])?),
        _ => None,
    };

    // --- next action -------------------------------------------------------
    let mut advance_target = None;
    let mut pending = None;
    let mut pending_signal: Option<OpenSignal> = None;
    let mut invalid_signal: Option<InvalidSignal> = None;
    let mut exchanges: Vec<Exchange> = Vec::new();
    let next_action = match task.state {
        TaskState::Created => {
            if rows::evidence_for_task(conn, &task.id, Some(EvidenceKind::ContextCollected))?
                .is_empty()
            {
                NextAction::CollectContext
            } else {
                advance_target = Some(TaskState::ContextReady);
                NextAction::Advance
            }
        }
        TaskState::ContextReady => match &plan_artifact {
            Some(plan) => {
                let produced_for_plan =
                    rows::evidence_for_task(conn, &task.id, Some(EvidenceKind::PlanProduced))?
                        .iter()
                        .any(|r| r.run_id == plan.run_id);
                if !produced_for_plan {
                    return inconsistent(format!(
                        "plan artifact '{}' exists without PLAN_PRODUCED",
                        plan.id
                    ));
                }
                advance_target = Some(TaskState::PlanReady);
                NextAction::Advance
            }
            None => NextAction::Plan,
        },
        TaskState::PlanReady => {
            advance_target = Some(TaskState::Implementing);
            NextAction::Advance
        }
        TaskState::Implementing => {
            if plan_artifact.is_none() {
                return inconsistent(format!(
                    "task '{}' is implementing without a plan artifact",
                    task.id
                ));
            }
            if impl_runs.is_empty() {
                NextAction::Dispatch
            } else if let Some(records) = latest.as_ref().filter(|r| r.diff_artifact.is_some()) {
                pending = pending_input(Some(records));
                if pending.is_some() {
                    NextAction::Dispatch
                } else {
                    advance_target = Some(TaskState::Implemented);
                    NextAction::Advance
                }
            } else {
                // The latest dispatch minted nothing: a lost diagnostic
                // (recover, then park), an open blocking signal (resolve,
                // or once answered continue the same attempt), or a
                // consumed no-op (a fresh attempt).
                let latest_run = &impl_runs[impl_runs.len() - 1];
                if let Some(invalid) = pending_invalid.take() {
                    if invalid.run.id != latest_run.id {
                        return inconsistent(format!(
                            "invalid stage-signal run '{}' is not the latest impl run",
                            invalid.run.id
                        ));
                    }
                    invalid_signal = Some(invalid);
                    NextAction::RecoverSignal
                } else {
                    pending = pending_input(previous.as_ref());
                    let stage = &bound[&latest_run.id].stage;
                    pending_signal = open_signal_for_run(
                        conn,
                        &task,
                        latest_run,
                        stage,
                        impl_attempts.last().copied(),
                    )?;
                    match &pending_signal {
                        Some(open) => {
                            let start = match group_ends.len() {
                                n if n >= 2 => group_ends[n - 2] + 1,
                                _ => 0,
                            };
                            let end = group_ends.last().copied().unwrap_or(0);
                            let ids: Vec<&str> = impl_markers[start..=end]
                                .iter()
                                .map(|(id, _)| id.as_str())
                                .collect();
                            exchanges = exchanges_for_runs(conn, &task.id, &ids)?;
                            if open.reply.is_none() {
                                NextAction::ResolveSignal
                            } else {
                                NextAction::Dispatch
                            }
                        }
                        None => NextAction::Dispatch,
                    }
                }
            }
        }
        TaskState::Implemented => {
            if !latest
                .as_ref()
                .is_some_and(|r| r.diff_artifact.is_some() && r.implementation_produced.is_some())
            {
                return inconsistent(format!(
                    "task '{}' is IMPLEMENTED without persisted DIFF evidence",
                    task.id
                ));
            }
            advance_target = Some(TaskState::Verifying);
            NextAction::Advance
        }
        TaskState::Verifying => {
            let Some(records) = latest.as_ref().filter(|r| r.diff_artifact.is_some()) else {
                return inconsistent(format!(
                    "task '{}' is VERIFYING without a persisted DIFF",
                    task.id
                ));
            };
            match &records.verification_tool_run {
                None => NextAction::Verify,
                Some(t) if matches!(t.status, RunStatus::Cancelled | RunStatus::Running) => {
                    NextAction::Verify
                }
                Some(t) if t.status == RunStatus::Failed && t.result_ref.is_none() => {
                    NextAction::Verify
                }
                Some(t) if t.status == RunStatus::Succeeded => {
                    if records.tests_passed.is_none() || records.test_result_artifact.is_none() {
                        return inconsistent(format!(
                            "task '{}' has a succeeded verification without its evidence pair",
                            task.id
                        ));
                    }
                    advance_target = Some(TaskState::Reviewing);
                    NextAction::Advance
                }
                Some(_) => {
                    advance_target = Some(TaskState::Implementing);
                    NextAction::Advance
                }
            }
        }
        TaskState::Reviewing => {
            let complete = latest.as_ref().is_some_and(|r| {
                r.diff_artifact.is_some()
                    && r.implementation_produced.is_some()
                    && r.tests_passed.is_some()
                    && r.test_result_artifact.is_some()
                    && r.verification_tool_run
                        .as_ref()
                        .is_some_and(|t| t.status == RunStatus::Succeeded)
            }) && plan_artifact.is_some()
                && plan_run.is_some();
            if !complete {
                return inconsistent(format!(
                    "task '{}' is REVIEWING without its full pinned input set",
                    task.id
                ));
            }
            let streak = streaks.last().cloned().unwrap_or_default();
            let latest_review = streak.last().copied();
            if let Some(review_id) = latest_review {
                pending_signal =
                    open_signal_for_run(conn, &task, &bound_runs[review_id], "review", None)?;
                if pending_signal.is_some() {
                    exchanges = exchanges_for_runs(conn, &task.id, &streak)?;
                }
            }
            if let Some(invalid) = pending_invalid.take() {
                if Some(invalid.run.id.as_str()) != latest_review {
                    return inconsistent(format!(
                        "invalid stage-signal run '{}' is not the latest review run",
                        invalid.run.id
                    ));
                }
                invalid_signal = Some(invalid);
                NextAction::RecoverSignal
            } else if pending_signal.as_ref().is_some_and(|s| s.reply.is_none()) {
                NextAction::ResolveSignal
            } else {
                NextAction::Review
            }
        }
        TaskState::ApprovalRequired | TaskState::Done => NextAction::Stop,
    };

    // An intended-invalid signal survives only as the recoverable last
    // bound run inside IMPLEMENTING/REVIEWING.
    if let Some(invalid) = pending_invalid {
        return inconsistent(format!(
            "invalid stage-signal run '{}' has no recoverable position in state {}",
            invalid.run.id, task.state
        ));
    }

    let needs_baseline_capture =
        next_action == NextAction::Dispatch && impl_runs.is_empty() && pin.is_none();
    let last_id = |kind: ArtifactKind| -> Result<Option<String>, BuildError> {
        Ok(rows::artifacts_for_task_kind(conn, &task.id, kind)?
            .last()
            .map(|a| a.id.clone()))
    };
    Ok(BuildPosition {
        last_diff_artifact_id: last_id(ArtifactKind::Diff)?,
        last_review_artifact_id: last_id(ArtifactKind::ReviewFinding)?,
        last_fix_packet_artifact_id: last_id(ArtifactKind::FixPacket)?,
        task,
        request,
        baseline_pin: pin,
        plan_artifact,
        plan_run,
        impl_runs,
        impl_attempts,
        latest_records: latest,
        pending_input: pending,
        pending_signal,
        invalid_signal,
        exchanges,
        in_flight_runs,
        in_flight_delivery_runs,
        in_flight_tool_runs,
        next_action,
        advance_target,
        needs_baseline_capture,
    })
}

/// One plan-chain successor edge.
enum Edge<'a> {
    Revision(&'a PlanRevision),
    Freeze(&'a RoomPlanFreeze),
}
