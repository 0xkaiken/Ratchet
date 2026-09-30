//! Ledger-bound stage-signal steps (reference `relay/core/stage_signals.py`,
//! P6.4): persisting a signal as a task-scoped bus message, resolving a
//! blocking signal through delivery, promoting a planner's answer into a
//! `Decision` (and, on an accepted supersede, a revised canonical plan),
//! and the durable escalation / diagnostic records a parked stage leaves.
//!
//! Every step is idempotent and resumes from ledger state; conversation is
//! coordination input, never authority.

use relay_domain::Timestamp;
use relay_domain::lifecycle::validate_provenance;
use relay_domain::new_id;
use relay_domain::policy::{PolicyEnvelope, PolicyRefusal, Principal};
use relay_domain::pytext::prefix;
use relay_domain::records::{
    Artifact, ArtifactKind, Decision, DecisionStatus, EventLogEntry, EventType, EvidenceRecord,
    Message, Run, RunStatus, Task,
};
use relay_domain::signal::{
    Escalation, PlanRevision, SIGNAL_KINDS, SIGNAL_SENDER, SignalDeliveryContext, SignalInvalid,
    StageSignal, check_signal_legal, compose_signal_body, is_blocking, legal_targets, message_type,
    parse_planner_decision, parse_stage_signal, reply_type,
};
use relay_domain::vocab::{AgentRole, EvidenceKind, MessageType};
use relay_store::records::{insert_artifact, insert_event};
use relay_store::{Store, StoreError, rows};
use rusqlite::Connection;

use crate::BuildError;
use crate::bus::{BusError, ConversationBus, DEFAULT_MAX_THREAD_DEPTH, PolicyGate, RoleResolver};
use crate::delivery::{AgentFactory, DeliveryError, MessageDelivery, deliveries_for_message};

/// The communication seams the build driver consumes.
pub struct SignalServices<'a> {
    pub resolver: &'a RoleResolver,
    pub gate: &'a PolicyGate,
    pub factory: &'a dyn AgentFactory,
}

impl SignalServices<'_> {
    pub fn bus(&self) -> ConversationBus<'_> {
        ConversationBus::new(Some(self.resolver), Some(self.gate))
    }

    fn delivery(&self) -> MessageDelivery<'_> {
        MessageDelivery {
            factory: self.factory,
            bus: self.bus(),
            gate: Some(self.gate),
            stage: None,
        }
    }
}

impl std::fmt::Debug for SignalServices<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignalServices").finish_non_exhaustive()
    }
}

/// Ledger-derived state of one stage run's blocking signal.
#[derive(Debug, Clone)]
pub struct OpenSignal {
    pub run: Run,
    pub signal: StageSignal,
    pub stage: String,
    pub attempt: Option<usize>,
    /// The latest signal message the run authored (earlier ones are
    /// superseded retries); `None` until the message is sent.
    pub message: Option<Message>,
    /// The canonical answering reply; `None` until materialized.
    pub reply: Option<Message>,
}

/// A run whose output is an intended-but-invalid signal whose diagnostic
/// is missing — the crash gap `recover_signal` closes.
#[derive(Debug, Clone)]
pub struct InvalidSignal {
    pub run: Run,
    pub stage: String,
    pub code: &'static str,
}

fn run_output(conn: &Connection, run: &Run) -> Result<Option<String>, StoreError> {
    let outputs = rows::artifacts_for_run_kind(conn, &run.id, ArtifactKind::RunOutput)?;
    if outputs.len() != 1 {
        return Ok(None);
    }
    Ok(Some(outputs[0].content.clone().unwrap_or_default()))
}

/// The run's persisted output parsed as a signal; `None` for ordinary
/// output and for intended-but-invalid signals.
pub fn signal_for_run_output(
    conn: &Connection,
    run: &Run,
) -> Result<Option<StageSignal>, StoreError> {
    Ok(run_output(conn, run)?.and_then(|text| parse_stage_signal(&text).ok().flatten()))
}

/// The contract-error code when the run's output is an intended-but-invalid
/// signal (strict parse failure or a stage-illegal signal).
pub fn invalid_signal_for_run_output(
    conn: &Connection,
    run: &Run,
) -> Result<Option<&'static str>, StoreError> {
    let Some(text) = run_output(conn, run)? else {
        return Ok(None);
    };
    Ok(match parse_stage_signal(&text) {
        Err(code) => Some(code),
        Ok(None) => None,
        Ok(Some(signal)) => check_signal_legal(&signal, run.role).err(),
    })
}

pub use crate::bus::canonical_replies;

// ---------------------------------------------------------------------------
// Durable records
// ---------------------------------------------------------------------------

fn signal_event(task: &Task, content: String, references: Vec<String>) -> EventLogEntry {
    let mut entry = EventLogEntry::new(EventType::ArtifactCreated, content, references);
    entry.task_id = Some(task.id.clone());
    entry.sender = Some(SIGNAL_SENDER.to_owned());
    entry
}

fn report(task: &Task, run_id: Option<&str>, content: String) -> Artifact {
    Artifact {
        id: new_id(),
        task_id: Some(task.id.clone()),
        room_id: None,
        run_id: run_id.map(str::to_owned),
        kind: ArtifactKind::Report,
        content_ref: None,
        content: Some(content),
        created_at: Timestamp::now().to_string(),
    }
}

fn escalations(
    conn: &Connection,
    task_id: &str,
) -> Result<Vec<(Artifact, Escalation)>, StoreError> {
    Ok(
        rows::artifacts_for_task_kind(conn, task_id, ArtifactKind::Report)?
            .into_iter()
            .filter_map(|a| {
                let content = a.content.as_deref().unwrap_or_default();
                if !content.contains("\"relay.build.escalation.v1\"") {
                    return None;
                }
                Escalation::decode(content).map(|e| (a, e))
            })
            .collect(),
    )
}

pub fn escalation_exists(
    conn: &Connection,
    task_id: &str,
    signal_message_id: &str,
) -> Result<bool, StoreError> {
    Ok(escalations(conn, task_id)?
        .iter()
        .any(|(_, e)| e.signal_message_id.as_deref() == Some(signal_message_id)))
}

/// One stalled exchange, recorded once per open signal (deduped on the
/// signal message, or on run + reason before a message exists).
#[derive(Debug, Clone, Copy)]
pub struct EscalationSite<'a> {
    pub stage: &'a str,
    pub attempt: Option<usize>,
    pub run_id: Option<&'a str>,
}

pub fn persist_escalation(
    store: &mut Store,
    task: &Task,
    site: EscalationSite<'_>,
    signal_message_id: Option<&str>,
    reason: &'static str,
    detail: &str,
) -> Result<Artifact, StoreError> {
    for (artifact, record) in escalations(store.conn(), &task.id)? {
        if signal_message_id.is_some() && record.signal_message_id.as_deref() == signal_message_id {
            return Ok(artifact);
        }
        if signal_message_id.is_none()
            && record.signal_message_id.is_none()
            && record.run_id.as_deref() == site.run_id
            && record.reason == reason
        {
            return Ok(artifact);
        }
    }
    let payload = Escalation {
        task_id: task.id.clone(),
        stage: site.stage.to_owned(),
        attempt: site.attempt,
        signal_message_id: signal_message_id.map(str::to_owned),
        run_id: site.run_id.map(str::to_owned),
        reason,
        detail: detail.to_owned(),
    };
    let artifact = report(task, site.run_id, payload.encode());
    let mut references = vec![
        format!("task:{}", task.id),
        format!("artifact:{}", artifact.id),
    ];
    if let Some(id) = signal_message_id {
        references.push(format!("message:{id}"));
    }
    if let Some(id) = site.run_id {
        references.push(format!("run:{id}"));
    }
    let entry = signal_event(
        task,
        format!("stage signal escalated: {reason}"),
        references,
    );
    store.transaction(|conn| {
        insert_artifact(conn, &artifact)?;
        insert_event(conn, &entry)?;
        Ok(())
    })?;
    Ok(artifact)
}

pub fn signal_diagnostic_for_run(
    conn: &Connection,
    task_id: &str,
    run_id: &str,
) -> Result<Option<Artifact>, StoreError> {
    Ok(
        rows::artifacts_for_task_kind(conn, task_id, ArtifactKind::Report)?
            .into_iter()
            .find(|a| {
                let content = a.content.as_deref().unwrap_or_default();
                content.contains("\"relay.build.signal.invalid.v1\"")
                    && SignalInvalid::decode(content).is_some_and(|p| p.run_id == run_id)
            }),
    )
}

/// Persist `relay.build.signal.invalid.v1` for an intended-but-invalid
/// signal; idempotent per (task, run).
pub fn persist_signal_diagnostic(
    store: &mut Store,
    task: &Task,
    run: &Run,
    stage: &str,
    code: &str,
) -> Result<Artifact, StoreError> {
    if let Some(existing) = signal_diagnostic_for_run(store.conn(), &task.id, &run.id)? {
        return Ok(existing);
    }
    let outputs = rows::artifacts_for_run_kind(store.conn(), &run.id, ArtifactKind::RunOutput)?;
    let output_artifact_id = (outputs.len() == 1).then(|| outputs[0].id.clone());
    let payload = SignalInvalid {
        task_id: task.id.clone(),
        run_id: run.id.clone(),
        stage: stage.to_owned(),
        code: code.to_owned(),
        output_artifact_id: output_artifact_id.clone(),
    };
    let artifact = report(task, Some(&run.id), payload.encode());
    let mut references = vec![
        format!("task:{}", task.id),
        format!("artifact:{}", artifact.id),
        format!("run:{}", run.id),
    ];
    if let Some(id) = &output_artifact_id {
        references.push(format!("artifact:{id}"));
    }
    let entry = signal_event(task, format!("stage signal rejected: {code}"), references);
    store.transaction(|conn| {
        insert_artifact(conn, &artifact)?;
        insert_event(conn, &entry)?;
        Ok(())
    })?;
    Ok(artifact)
}

// ---------------------------------------------------------------------------
// Sending
// ---------------------------------------------------------------------------

/// Translate a validated signal into a task-scoped bus message.
fn compose_signal_message(
    task: &Task,
    run: &Run,
    signal: &StageSignal,
    retry_of: Option<&str>,
    context: Option<&SignalDeliveryContext>,
) -> Message {
    let (content, references) = compose_signal_body(signal, retry_of, context);
    Message {
        run_id: Some(run.id.clone()),
        room_id: task.room_id.clone(),
        task_id: Some(task.id.clone()),
        recipient_role: Some(signal.to_role.clone()),
        blocking: signal.is_blocking(),
        references,
        ..Message::new(&run.agent, signal.message_type(), content)
    }
}

/// Best-effort send of a non-blocking `note`: a refusal never parks the
/// stage, it leaves a durable escalation explaining why.
pub fn send_note_signal(
    store: &mut Store,
    services: &SignalServices<'_>,
    task: &Task,
    run: &Run,
    signal: &StageSignal,
    stage: &str,
    attempt: Option<usize>,
) -> Result<Option<Artifact>, BuildError> {
    let site = EscalationSite {
        stage,
        attempt,
        run_id: Some(&run.id),
    };
    let escalate = |store: &mut Store, reason: &'static str, detail: &str| {
        persist_escalation(store, task, site, None, reason, detail).map(Some)
    };
    match services.resolver.resolve_role(&signal.to_role) {
        None => {
            return Ok(escalate(
                store,
                "unresolved_role",
                &format!(
                    "note to role '{}' resolves to no configured agent",
                    signal.to_role
                ),
            )?);
        }
        Some(agent) if agent == run.agent => {
            return Ok(escalate(
                store,
                "self_send",
                &format!(
                    "note to role '{}' resolves to the emitting agent",
                    signal.to_role
                ),
            )?);
        }
        Some(_) => {}
    }
    let message = compose_signal_message(task, run, signal, None, None);
    match services
        .bus()
        .send(store, message, DEFAULT_MAX_THREAD_DEPTH)
    {
        Ok(_) => Ok(None),
        Err(BusError::Store(err)) => Err(err.into()),
        Err(err) => Ok(escalate(store, "policy_refused", &err.to_string())?),
    }
}

// ---------------------------------------------------------------------------
// Resolving a blocking signal
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum SignalResolution {
    Answered {
        reply: Box<Message>,
        decision: Option<Box<Decision>>,
    },
    Escalated(Artifact),
}

enum Sent {
    Message(Message),
    Escalated(Artifact),
}

fn escalate_send_error(err: BusError) -> Result<(&'static str, String), BuildError> {
    Ok(match err {
        BusError::Store(err) => return Err(err.into()),
        BusError::Policy(
            PolicyRefusal::BlockingBudgetExhausted(t)
            | PolicyRefusal::StageBlockingBudgetExhausted(t),
        ) => ("budget_exhausted", t),
        BusError::Policy(
            PolicyRefusal::TurnBudgetExhausted(t) | PolicyRefusal::StageTurnBudgetExhausted(t),
        ) => ("turn_budget_exhausted", t),
        other => ("policy_refused", other.to_string()),
    })
}

fn send_signal(
    store: &mut Store,
    services: &SignalServices<'_>,
    task: &Task,
    open: &OpenSignal,
    retry_of: Option<&str>,
    context: &SignalDeliveryContext,
) -> Result<Sent, BuildError> {
    let site = EscalationSite {
        stage: &open.stage,
        attempt: open.attempt,
        run_id: Some(&open.run.id),
    };
    let to_role = &open.signal.to_role;
    let refused = match services.resolver.resolve_role(to_role) {
        None => Some((
            "unresolved_role",
            format!("role '{to_role}' resolves to no configured agent"),
        )),
        Some(agent) if agent == open.run.agent => Some((
            "self_send",
            format!("role '{to_role}' resolves to the emitting agent"),
        )),
        Some(_) => None,
    };
    let refused = match refused {
        Some(refused) => refused,
        None => {
            let message =
                compose_signal_message(task, &open.run, &open.signal, retry_of, Some(context));
            match services
                .bus()
                .send(store, message, DEFAULT_MAX_THREAD_DEPTH)
            {
                Ok(saved) => return Ok(Sent::Message(saved)),
                Err(err) => escalate_send_error(err)?,
            }
        }
    };
    let artifact = persist_escalation(store, task, site, None, refused.0, &refused.1)?;
    Ok(Sent::Escalated(artifact))
}

/// Advance one open blocking signal one step, resuming from ledger state:
/// send the message (if absent) → deliver and materialize the canonical
/// reply (or escalate and park) → promote a parseable planner decision.
pub async fn resolve_open_signal(
    store: &mut Store,
    services: &SignalServices<'_>,
    task: &Task,
    open: &OpenSignal,
    context: &SignalDeliveryContext,
) -> Result<SignalResolution, BuildError> {
    let site = EscalationSite {
        stage: &open.stage,
        attempt: open.attempt,
        run_id: Some(&open.run.id),
    };
    let escalate = |store: &mut Store, reason: &'static str, detail: &str, message: &Message| {
        persist_escalation(store, task, site, Some(&message.id), reason, detail)
            .map(SignalResolution::Escalated)
            .map_err(BuildError::from)
    };

    let mut message = match &open.message {
        Some(message) => message.clone(),
        None => match send_signal(store, services, task, open, None, context)? {
            Sent::Message(message) => message,
            Sent::Escalated(artifact) => return Ok(SignalResolution::Escalated(artifact)),
        },
    };

    let reply = match &open.reply {
        Some(reply) => reply.clone(),
        None => {
            let deliveries = deliveries_for_message(store.conn(), &message.id)?;
            if deliveries.len() > 1 {
                return escalate(
                    store,
                    "delivery_failed",
                    &format!(
                        "multiple MESSAGE_DELIVERED markers for message {}",
                        message.id
                    ),
                    &message,
                );
            }
            if let Some(entry) = deliveries.first() {
                let run = match entry.references.iter().find_map(|r| r.strip_prefix("run:")) {
                    Some(id) => rows::load_run(store.conn(), id)?,
                    None => None,
                };
                let Some(run) = run else {
                    return escalate(
                        store,
                        "delivery_failed",
                        "MESSAGE_DELIVERED marker carries no resolvable run ref",
                        &message,
                    );
                };
                match run.status {
                    RunStatus::Running => {
                        return escalate(
                            store,
                            "delivery_pending",
                            &format!(
                                "delivery run {} still in flight — settle with `relay continue --settle-interrupted` if it is a zombie",
                                run.id
                            ),
                            &message,
                        );
                    }
                    RunStatus::Failed | RunStatus::Cancelled => {
                        if !escalation_exists(store.conn(), &task.id, &message.id)? {
                            return escalate(
                                store,
                                "delivery_failed",
                                &format!(
                                    "delivery run {} ended {} with no reply — `relay continue` retries the exchange once",
                                    run.id, run.status
                                ),
                                &message,
                            );
                        }
                        // At-most-once delivery: retry with a superseding
                        // send bound to the same signal.
                        match send_signal(store, services, task, open, Some(&message.id), context)?
                        {
                            Sent::Message(retried) => message = retried,
                            Sent::Escalated(artifact) => {
                                return Ok(SignalResolution::Escalated(artifact));
                            }
                        }
                    }
                    RunStatus::Succeeded => {}
                }
            }
            let reply_kind = reply_type(&open.signal.kind);
            let outcome = services
                .delivery()
                .deliver_and_reply(store, &message.id, reply_kind, DEFAULT_MAX_THREAD_DEPTH)
                .await;
            let outcome = match outcome {
                Ok(outcome) => outcome,
                Err(err) => {
                    let (reason, detail) = match err {
                        DeliveryError::Store(err) => return Err(err.into()),
                        DeliveryError::Unported { what, slice } => {
                            return Err(BuildError::Unported { what, slice });
                        }
                        DeliveryError::Pending(t) => ("delivery_pending", t),
                        DeliveryError::Bus(BusError::Policy(p)) => match p {
                            PolicyRefusal::BlockingBudgetExhausted(t)
                            | PolicyRefusal::StageBlockingBudgetExhausted(t) => {
                                ("budget_exhausted", t)
                            }
                            PolicyRefusal::TurnBudgetExhausted(t)
                            | PolicyRefusal::StageTurnBudgetExhausted(t) => {
                                ("turn_budget_exhausted", t)
                            }
                            other => ("policy_refused", other.to_string()),
                        },
                        other => ("delivery_failed", other.to_string()),
                    };
                    return escalate(store, reason, &detail, &message);
                }
            };
            match outcome.reply {
                Some(reply) => reply,
                None => {
                    return escalate(
                        store,
                        "delivery_failed",
                        "delivery run failed before producing a reply",
                        &message,
                    );
                }
            }
        }
    };

    let decision = promote_planner_decision(
        store,
        task,
        &message,
        &reply,
        context.plan_artifact_id.as_deref(),
    )?;
    Ok(SignalResolution::Answered {
        reply: Box::new(reply),
        decision: decision.map(Box::new),
    })
}

// ---------------------------------------------------------------------------
// Planner decisions
// ---------------------------------------------------------------------------

fn decision_promoted(
    conn: &Connection,
    task_id: &str,
    message_id: &str,
) -> Result<bool, StoreError> {
    let reference = format!("message:{message_id}");
    Ok(
        rows::events_of_type_for_task(conn, EventType::DecisionProposed, task_id)?
            .iter()
            .any(|e| e.references.contains(&reference)),
    )
}

/// Reference `_scope` for a task- or Room-scoped decision.
fn in_scope(
    conn: &Connection,
    decision: &Decision,
    task_id: Option<&str>,
    room_id: Option<&str>,
    evidence: bool,
) -> Result<bool, StoreError> {
    if let Some(decision_task) = decision.task_id.as_deref() {
        if task_id != Some(decision_task) {
            return Ok(false);
        }
        return Ok(room_id == decision.room_id.as_deref()
            || (evidence && decision.room_id.is_some() && room_id.is_none()));
    }
    let Some(decision_room) = decision.room_id.as_deref() else {
        return Ok(false);
    };
    let Some(task_id) = task_id else {
        return Ok(room_id == Some(decision_room));
    };
    Ok(rows::load_task(conn, task_id)?.is_some_and(|t| {
        t.room_id.as_deref() == Some(decision_room)
            && (room_id == Some(decision_room) || (evidence && room_id.is_none()))
    }))
}

/// One explicit citation (reference `validate_decision_reference`);
/// `Ok(false)` when it is missing, foreign, cyclic or malformed.
fn reference_is_valid(
    conn: &Connection,
    decision: &Decision,
    reference: &str,
    seen: &[String],
) -> Result<bool, StoreError> {
    let Some((kind, record_id)) = reference.split_once(':') else {
        return Ok(false);
    };
    if record_id.is_empty() {
        return Ok(false);
    }
    match kind {
        "message" => Ok(match rows::load_message(conn, record_id)? {
            Some(m) => in_scope(
                conn,
                decision,
                m.task_id.as_deref(),
                m.room_id.as_deref(),
                false,
            )?,
            None => false,
        }),
        // Findings are Room records (slice R6); a task-only decision can
        // never cite one in scope.
        "finding" => Ok(false),
        "plan" | "artifact" => Ok(match rows::load_artifact(conn, record_id)? {
            Some(a) if kind != "plan" || a.kind == ArtifactKind::Plan => in_scope(
                conn,
                decision,
                a.task_id.as_deref(),
                a.room_id.as_deref(),
                false,
            )?,
            _ => false,
        }),
        "evidence" => {
            let Some(record) = rows::load_evidence(conn, record_id)? else {
                return Ok(false);
            };
            if validate_provenance(&record).is_err() {
                return Ok(false);
            }
            let Some(task) = rows::load_task(conn, &record.task_id)? else {
                return Ok(false);
            };
            if !in_scope(conn, decision, Some(&task.id), None, true)? {
                return Ok(false);
            }
            if let Some(run_id) = &record.run_id
                && !rows::load_run(conn, run_id)?
                    .is_some_and(|r| r.task_id.as_deref() == Some(record.task_id.as_str()))
            {
                return Ok(false);
            }
            if let Some(tool_run_id) = &record.tool_run_id {
                let parent =
                    match rows::load_tool_run(conn, tool_run_id)?.and_then(|t| t.parent_run_id) {
                        Some(parent_id) => rows::load_run(conn, &parent_id)?,
                        None => None,
                    };
                if !parent.is_some_and(|p| p.task_id.as_deref() == Some(record.task_id.as_str())) {
                    return Ok(false);
                }
            }
            if let Some(artifact_id) = &record.artifact_id
                && !rows::load_artifact(conn, artifact_id)?
                    .is_some_and(|a| a.task_id.as_deref() == Some(record.task_id.as_str()))
            {
                return Ok(false);
            }
            Ok(true)
        }
        "decision" => {
            let Some(record) = rows::load_decision(conn, record_id)? else {
                return Ok(false);
            };
            if record.id == decision.id
                || seen.contains(&record.id)
                || !in_scope(
                    conn,
                    decision,
                    record.task_id.as_deref(),
                    record.room_id.as_deref(),
                    false,
                )?
            {
                return Ok(false);
            }
            let mut deeper = seen.to_vec();
            deeper.push(record.id.clone());
            for child in record
                .references
                .iter()
                .filter(|r| r.starts_with("decision:"))
            {
                if !reference_is_valid(conn, decision, child, &deeper)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn references_are_valid(conn: &Connection, decision: &Decision) -> Result<bool, StoreError> {
    if let Some(task_id) = &decision.task_id
        && !rows::load_task(conn, task_id)?.is_some_and(|t| t.room_id == decision.room_id)
    {
        return Ok(false);
    }
    for reference in &decision.references {
        if !reference_is_valid(conn, decision, reference, &[])? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn event_between(
    kind: EventType,
    task: &Task,
    sender: &str,
    recipient: &str,
    content: String,
    references: Vec<String>,
) -> EventLogEntry {
    let mut entry = EventLogEntry::new(kind, content, references);
    entry.room_id = task.room_id.clone();
    entry.task_id = Some(task.id.clone());
    entry.sender = Some(sender.to_owned());
    entry.recipient = Some(recipient.to_owned());
    entry
}

/// Promote a parseable `relay.planner_decision.v1` reply atomically: the
/// `Decision` and its events, plus — on an accepted supersede — the new
/// PLAN, its `relay.plan_revision.v1` link and PLAN_PRODUCED evidence.
fn promote_planner_decision(
    store: &mut Store,
    task: &Task,
    message: &Message,
    reply: &Message,
    current_plan_artifact_id: Option<&str>,
) -> Result<Option<Decision>, BuildError> {
    if !matches!(message.kind, MessageType::Challenge | MessageType::Proposal) {
        return Ok(None);
    }
    if decision_promoted(store.conn(), &task.id, &message.id)? {
        return Ok(None);
    }
    let Some(payload) = parse_planner_decision(&reply.content) else {
        return Ok(None);
    };
    let accepted = payload.accept;
    let supersede = accepted && payload.supersede && current_plan_artifact_id.is_some();
    let decision = Decision {
        rationale: payload.rationale.clone(),
        proposed_by: Some(message.sender.clone()),
        accepted_by: accepted.then(|| reply.sender.clone()),
        room_id: task.room_id.clone(),
        source_reply_id: Some(reply.id.clone()),
        task_id: Some(task.id.clone()),
        references: payload.references.clone(),
        ..Decision::new(
            &payload.statement,
            if accepted {
                DecisionStatus::Accepted
            } else {
                DecisionStatus::Rejected
            },
        )
    };
    if !references_are_valid(store.conn(), &decision)? {
        return Ok(None);
    }
    let exchange_refs = vec![
        format!("task:{}", task.id),
        format!("decision:{}", decision.id),
        format!("message:{}", message.id),
        format!("message:{}", reply.id),
    ];
    let proposed = event_between(
        EventType::DecisionProposed,
        task,
        &message.sender,
        &reply.sender,
        format!(
            "decision proposed via {}: {}",
            message.kind,
            prefix(&payload.statement, 120)
        ),
        exchange_refs.clone(),
    );
    let decided = event_between(
        if accepted {
            EventType::DecisionAccepted
        } else {
            EventType::DecisionRejected
        },
        task,
        &reply.sender,
        &message.sender,
        format!(
            "decision {} by agent '{}'",
            if accepted { "accepted" } else { "rejected" },
            reply.sender
        ),
        exchange_refs,
    );
    let revision = match (supersede, current_plan_artifact_id) {
        (true, Some(current)) => {
            let plan = Artifact {
                kind: ArtifactKind::Plan,
                content: payload.revised_plan.clone(),
                ..report(task, reply.run_id.as_deref(), String::new())
            };
            let link = PlanRevision {
                task_id: task.id.clone(),
                plan_artifact_id: plan.id.clone(),
                supersedes_plan_artifact_id: current.to_owned(),
                decision_id: decision.id.clone(),
                signal_message_id: message.id.clone(),
                reply_message_id: reply.id.clone(),
                author_run_id: reply.run_id.clone().unwrap_or_default(),
            };
            let link_artifact = report(task, reply.run_id.as_deref(), link.encode());
            let mut evidence = EvidenceRecord::new(
                EvidenceKind::PlanProduced,
                &task.id,
                format!("agent:{}", reply.sender),
            )
            .with_artifact(&plan.id);
            evidence.run_id = reply.run_id.clone();
            Some((plan, link_artifact, evidence))
        }
        _ => None,
    };
    let created = |artifact: &Artifact| {
        let mut entry = signal_event(
            task,
            format!("plan revision minted via {}", message.kind),
            vec![
                format!("task:{}", task.id),
                format!("artifact:{}", artifact.id),
            ],
        );
        entry.room_id = task.room_id.clone();
        entry
    };
    store.transaction(|conn| {
        rows::insert_decision(conn, &decision)?;
        insert_event(conn, &proposed)?;
        insert_event(conn, &decided)?;
        if let Some((plan, link, evidence)) = &revision {
            insert_artifact(conn, plan)?;
            insert_artifact(conn, link)?;
            rows::record_evidence(conn, evidence)?;
            insert_event(conn, &created(plan))?;
            insert_event(conn, &created(link))?;
        }
        Ok(())
    })?;
    Ok(Some(decision))
}

// ---------------------------------------------------------------------------
// Prompt appendices
// ---------------------------------------------------------------------------

/// True iff a signal of `kind` to `to_role` is executable now: the role
/// resolves to a distinct configured agent and policy admits the send edge
/// and the reply edge (plus both budgets for blocking kinds).
fn deliverable(
    conn: &Connection,
    services: &SignalServices<'_>,
    task: &Task,
    sender_role: AgentRole,
    sender_agent: &str,
    kind: &str,
    to_role: AgentRole,
) -> Result<bool, StoreError> {
    match services.resolver.resolve_role(to_role.as_str()) {
        Some(agent) if agent != sender_agent => {}
        _ => return Ok(false),
    }
    let blocking = is_blocking(kind);
    let envelope = |sender, recipient, kind, blocking| PolicyEnvelope {
        sender: Principal::Role(sender),
        recipient: Principal::Role(recipient),
        kind,
        blocking,
        room_id: task.room_id.clone(),
        task_id: Some(task.id.clone()),
    };
    let gate = services.gate;
    if gate
        .check_edge(&envelope(
            sender_role,
            to_role,
            message_type(kind),
            blocking,
        ))
        .is_err()
    {
        return Ok(false);
    }
    if blocking {
        let reply = reply_type(kind).unwrap_or(MessageType::Note);
        if gate
            .check_edge(&envelope(to_role, sender_role, reply, false))
            .is_err()
        {
            return Ok(false);
        }
        let room = task.room_id.as_deref();
        for check in [
            gate.check_blocking_budget(conn, room, Some(&task.id)),
            gate.check_turn_budget(conn, room, Some(&task.id)),
        ] {
            match check {
                Ok(()) => {}
                Err(BusError::Store(err)) => return Err(err),
                Err(_) => return Ok(false),
            }
        }
    }
    Ok(true)
}

/// Prompt appendix advertising only currently deliverable signals.
pub fn signal_appendix(
    conn: &Connection,
    services: &SignalServices<'_>,
    task: &Task,
    sender_role: AgentRole,
    sender_agent: &str,
) -> Result<String, StoreError> {
    let mut available = Vec::new();
    for kind in SIGNAL_KINDS {
        let mut targets: Vec<AgentRole> = legal_targets(sender_role, kind)
            .map(<[AgentRole]>::to_vec)
            .unwrap_or_default();
        targets.sort_by_key(|r| r.as_str());
        for target in targets {
            if deliverable(
                conn,
                services,
                task,
                sender_role,
                sender_agent,
                kind,
                target,
            )? {
                available.push((kind, target));
            }
        }
    }
    Ok(relay_domain::signal::signal_appendix(&available))
}

/// Prompt appendix embedding NOTE signals addressed to one role.
pub fn notes_appendix(
    conn: &Connection,
    task_id: &str,
    role: AgentRole,
) -> Result<String, StoreError> {
    Ok(relay_domain::signal::notes_appendix(&rows::notes_for_role(
        conn,
        task_id,
        role.as_str(),
    )?))
}
