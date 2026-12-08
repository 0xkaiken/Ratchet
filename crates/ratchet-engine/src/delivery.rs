//! Ratchet-mediated message delivery (reference `ratchet/core/delivery.py`,
//! P4.2/P4.3; App. D.8/D.11-P4): binds a persisted `Message` to a fresh
//! recipient Run through the crash-safe `run_ask` spine and materializes
//! the recipient's answer as the canonical reply.
//!
//! * the binding marker (`MESSAGE_DELIVERED`) commits inside the delivery
//!   run's Tx1, together with the duplicate check and the turn budget —
//!   initiation is at-most-once, unconditionally;
//! * runner recipients always run on an explicit READ_ONLY grant;
//! * the prompt is the deterministic D15 envelope.
//!
//! Room-scoped deliveries re-check the persisted Room's OPEN fence inside
//! Tx1; protocol stage deliveries are admitted against their stage.
//!
//! P7.4 session continuation: a delivery may carry a resume handle for a
//! runner seat. When the runner positively rejects it, the same initiation
//! continues exactly once on a fresh run bound by a
//! `MESSAGE_DELIVERY_FALLBACK` marker; the spine's durable
//! `RUN_SESSION_RESUME_REJECTED` marker keeps that fallback owed across a
//! crash, and recovery runs it.

use ratchet_domain::agent::{Agent, AgentErrorKind, AgentRequest};
use ratchet_domain::policy::{
    PolicyEnvelope, PolicyRefusal, REPLY_ADMISSION_REFERENCE_PREFIX, principal_for_sender,
    reply_admission_reference,
};
use ratchet_domain::pytext::{repr_opt, repr_str};
use ratchet_domain::records::{ArtifactKind, EventLogEntry, EventType, Message, Run, RunStatus};
use ratchet_domain::vocab::{AgentRole, BackendType, MessageType, RunnerCapability};
use ratchet_store::{Store, StoreError, rows};
use rusqlite::Connection;

use crate::ask::{AskError, run_ask_bound};
use crate::bus::{
    BusError, ConversationBus, PolicyGate, policy_envelope, preflight_reply_depth,
    validate_authorship,
};
use crate::rooms::RoomError;
use crate::stage::StageAdmission;

pub const DELIVERY_SENDER: &str = "ratchet:delivery";

/// Why a delivery was not initiated or its reply not materialized.
#[derive(Debug, thiserror::Error)]
pub enum DeliveryError {
    /// Typed pre-run refusal (reference `DeliveryRefusal` and subclasses).
    #[error("{0}")]
    Refusal(String),
    /// Reference `DeliveryPendingRefusal`: the delivery run is in flight.
    #[error("{0}")]
    Pending(String),
    /// Reference `DuplicateDeliveryRefusal`: at-most-once initiation.
    #[error("{0}")]
    Duplicate(String),
    /// Reference `DuplicateFallbackRefusal`: one fallback per initiation.
    #[error("{0}")]
    DuplicateFallback(String),
    /// The Room fence refused the binding (closed or missing Room).
    #[error("{0}")]
    Room(String),
    #[error("{0}")]
    Bus(BusError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<BusError> for DeliveryError {
    fn from(err: BusError) -> Self {
        match err {
            BusError::Store(err) => DeliveryError::Store(err),
            other => DeliveryError::Bus(other),
        }
    }
}

fn refusal<T>(message: String) -> Result<T, DeliveryError> {
    Err(DeliveryError::Refusal(message))
}

/// Builds configured logical agents for delivery (reference
/// `AgentFactory`). Runner agents come back bound to READ_ONLY.
pub trait AgentFactory {
    fn build_read_only(&self, name: &str) -> Result<Box<dyn Agent>, String>;
    fn model_of(&self, name: &str) -> Result<Option<String>, String>;
}

/// A recipient built ahead of the delivery (reference `prepare_recipient`):
/// the agent instance the delivery runs, and its configured model.
pub struct PreparedRecipient {
    pub name: String,
    pub agent: Box<dyn Agent>,
    pub model: Option<String>,
}

impl std::fmt::Debug for PreparedRecipient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedRecipient")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Caller-derived additions to one delivery (P7.4 Room context): a suffix
/// outside the frozen D15 envelope, the suffix for a fallback run, and a
/// session continuation handle.
#[derive(Debug, Clone, Default)]
pub struct DeliveryContext {
    pub prompt_suffix: String,
    /// Defaults to `prompt_suffix`.
    pub fallback_prompt_suffix: Option<String>,
    pub resume_session_ref: Option<String>,
}

impl DeliveryContext {
    fn fallback_suffix(&self) -> &str {
        self.fallback_prompt_suffix
            .as_deref()
            .unwrap_or(&self.prompt_suffix)
    }
}

/// The newest persisted session handle of one Room seat (P7.4): delivery
/// markers newest first, accepted only when the message was addressed to
/// this seat and the run used the requested model.
pub fn latest_session_ref(
    conn: &Connection,
    room_id: &str,
    agent_name: &str,
    role: &str,
    model: Option<&str>,
) -> Result<Option<String>, StoreError> {
    let mut markers: Vec<EventLogEntry> = rows::events_of_type(conn, EventType::MessageDelivered)?
        .into_iter()
        .chain(rows::events_of_type(
            conn,
            EventType::MessageDeliveryFallback,
        )?)
        .filter(|e| e.room_id.as_deref() == Some(room_id))
        .collect();
    markers.sort_by_key(|e| std::cmp::Reverse(e.sequence));
    for marker in markers {
        if marker.recipient.as_deref() != Some(agent_name) {
            continue;
        }
        let mut message_id = None;
        let mut run_id = None;
        for reference in &marker.references {
            if let Some(id) = reference.strip_prefix("message:") {
                message_id = Some(id);
            } else if let Some(id) = reference.strip_prefix("run:") {
                run_id = Some(id);
            }
        }
        let (Some(message_id), Some(run_id)) = (message_id, run_id) else {
            continue;
        };
        let Some(message) = rows::load_message(conn, message_id)? else {
            continue;
        };
        if message.recipient_role.as_deref() != Some(role)
            || message.recipient.as_deref() != Some(agent_name)
        {
            continue;
        }
        if let Some(run) = rows::load_run(conn, run_id)?
            && run.agent == agent_name
            && run.role.as_str() == role
            && run.model.as_deref() == model
            && let Some(reference) = run.external_session_ref.filter(|r| !r.is_empty())
        {
            return Ok(Some(reference));
        }
    }
    Ok(None)
}

/// The outcome of `deliver_and_reply`: the delivery run (when one exists)
/// and the canonical reply, `None` when the recipient run failed.
#[derive(Debug, Clone)]
pub struct DeliveryReply {
    pub run: Option<Run>,
    pub error: Option<String>,
    pub reply: Option<Message>,
}

const DELIVERY_ENVELOPE_HEAD: &str = "You received a message via the Ratchet conversation bus.";

/// D15: deterministic, bounded, fixed field order.
fn envelope(message: &Message) -> String {
    format!(
        "{DELIVERY_ENVELOPE_HEAD}\nFROM: {}\nTYPE: {}\nBLOCKING: {}\n\nMESSAGE:\n{}",
        message.sender,
        message.kind,
        if message.blocking { "true" } else { "false" },
        message.content
    )
}

/// D11: the addressed role wins; direct deliveries speak as PARTICIPANT.
fn role_for(message: &Message) -> Result<AgentRole, DeliveryError> {
    match message.recipient_role.as_deref() {
        None => Ok(AgentRole::Participant),
        Some(role) => AgentRole::parse(role).ok_or_else(|| {
            DeliveryError::Refusal(format!(
                "recipient role {} is not a valid AgentRole — delivery refused",
                repr_str(role)
            ))
        }),
    }
}

fn resolve_reply_type(
    parent: MessageType,
    requested: Option<MessageType>,
) -> Result<MessageType, DeliveryError> {
    match requested {
        Some(MessageType::System) => refusal(
            "MessageType.SYSTEM is reserved for ratchet-authored system messages".to_owned(),
        ),
        Some(kind) => Ok(kind),
        None if parent == MessageType::ClarificationRequest => {
            Ok(MessageType::ClarificationResponse)
        }
        None => refusal(format!(
            "explicit reply_type required when replying to message of type '{parent}'"
        )),
    }
}

fn deliverable_recipient(message: &Message) -> Result<String, DeliveryError> {
    match message.recipient.as_deref() {
        Some(r) if !r.contains(':') => Ok(r.to_owned()),
        other => refusal(format!(
            "message '{}' has no deliverable recipient: {} — recipients are bare logical-agent identities",
            message.id,
            repr_opt(other)
        )),
    }
}

/// `MESSAGE_DELIVERED` markers binding this message to runs, in order.
pub fn deliveries_for_message(
    conn: &Connection,
    message_id: &str,
) -> Result<Vec<EventLogEntry>, StoreError> {
    let reference = format!("message:{message_id}");
    Ok(rows::events_of_type(conn, EventType::MessageDelivered)?
        .into_iter()
        .filter(|e| e.references.contains(&reference))
        .collect())
}

/// D10 binding marker: bounded metadata, message + run + scope refs.
fn binding_marker(message: &Message, run: &Run, admitted: Option<MessageType>) -> EventLogEntry {
    let role_note = message
        .recipient_role
        .as_deref()
        .filter(|r| !r.is_empty())
        .map(|r| format!(" via role '{r}'"))
        .unwrap_or_default();
    let mut references = vec![format!("message:{}", message.id), format!("run:{}", run.id)];
    if let Some(room) = message.room_id.as_deref().filter(|r| !r.is_empty()) {
        references.push(format!("room:{room}"));
    }
    if let Some(task) = message.task_id.as_deref().filter(|t| !t.is_empty()) {
        references.push(format!("task:{task}"));
    }
    if let Some(kind) = admitted {
        references.push(reply_admission_reference(kind));
    }
    let mut entry = EventLogEntry::new(
        EventType::MessageDelivered,
        format!(
            "{} from {} to {}{role_note} bound to run {}",
            message.kind,
            message.sender,
            message.recipient.as_deref().unwrap_or("None"),
            run.id
        ),
        references,
    );
    entry.stage_key = message.stage_key.clone();
    entry.room_id = message.room_id.clone();
    entry.task_id = message.task_id.clone();
    entry.sender = Some(DELIVERY_SENDER.to_owned());
    entry.recipient = message.recipient.clone();
    entry
}

fn build_reply(parent: &Message, run: &Run, content: &str, kind: MessageType) -> Message {
    Message {
        stage_key: parent.stage_key.clone(),
        recipient: Some(parent.sender.clone()),
        reply_to_id: Some(parent.id.clone()),
        run_id: Some(run.id.clone()),
        room_id: parent.room_id.clone(),
        task_id: parent.task_id.clone(),
        ..Message::new(
            parent.recipient.as_deref().unwrap_or_default(),
            kind,
            content,
        )
    }
}

/// Deliver one persisted message into one recipient agent run.
pub struct MessageDelivery<'a> {
    pub factory: &'a dyn AgentFactory,
    pub bus: ConversationBus<'a>,
    pub gate: Option<&'a PolicyGate>,
    /// Must be the bus's stage.
    pub stage: Option<&'a StageAdmission>,
}

fn stage_refusal<T>(message: &str) -> Result<T, DeliveryError> {
    Err(DeliveryError::Bus(BusError::Policy(
        PolicyRefusal::StageContext(message.to_owned()),
    )))
}

fn policy(err: PolicyRefusal) -> DeliveryError {
    DeliveryError::Bus(BusError::Policy(err))
}

impl std::fmt::Debug for MessageDelivery<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessageDelivery")
            .field("gate", &self.gate)
            .finish_non_exhaustive()
    }
}

impl MessageDelivery<'_> {
    /// Deliver `message_id` and materialize its canonical reply,
    /// idempotently: a delivered message recovers its run's outcome; a
    /// materialized reply is returned as-is.
    pub async fn deliver_and_reply(
        &self,
        store: &mut Store,
        message_id: &str,
        reply_type: Option<MessageType>,
        max_thread_depth: usize,
    ) -> Result<DeliveryReply, DeliveryError> {
        self.deliver_and_reply_with(
            store,
            message_id,
            reply_type,
            max_thread_depth,
            &DeliveryContext::default(),
            None,
        )
        .await
    }

    /// [`MessageDelivery::deliver_and_reply`] with caller context and an
    /// optionally prepared recipient (P7.4 Room exchanges).
    pub async fn deliver_and_reply_with(
        &self,
        store: &mut Store,
        message_id: &str,
        reply_type: Option<MessageType>,
        max_thread_depth: usize,
        context: &DeliveryContext,
        prepared: Option<PreparedRecipient>,
    ) -> Result<DeliveryReply, DeliveryError> {
        let Some(message) = rows::load_message(store.conn(), message_id)? else {
            return refusal(format!("message '{message_id}' does not exist"));
        };
        self.check_stage_message(&message)?;
        deliverable_recipient(&message)?;
        let reply_type = resolve_reply_type(message.kind, reply_type)?;
        match preflight_reply_depth(store.conn(), &message, max_thread_depth) {
            Ok(_) => {}
            Err(BusError::RoundTrip(text)) => return refusal(text),
            Err(BusError::Reply(text)) => {
                return refusal(format!("preflight thread ancestry check failed: {text}"));
            }
            Err(other) => return Err(other.into()),
        }

        let deliveries = deliveries_for_message(store.conn(), &message.id)?;
        if deliveries.is_empty() && self.gate.is_some() {
            let role = role_for(&message)?;
            self.check_reply_edge(store.conn(), &message, reply_type, role)?;
        }
        if let Some(marker) = deliveries.first() {
            if let Some(stage) = self.stage {
                if deliveries.len() != 1 {
                    return stage_refusal("stage request has contradictory delivery bindings");
                }
                stage
                    .check_record(
                        marker.room_id.as_deref(),
                        marker.task_id.as_deref(),
                        marker.stage_key.as_deref(),
                        false,
                    )
                    .map_err(policy)?;
            }
            return self
                .recover(
                    store,
                    &message,
                    marker,
                    reply_type,
                    max_thread_depth,
                    context,
                    prepared,
                )
                .await;
        }

        let admitted = self.gate.map(|_| reply_type);
        let (run, response, error) = self
            .deliver(store, &message, admitted, context, prepared)
            .await?;
        let Some(output) = response else {
            return Ok(DeliveryReply {
                run: Some(run),
                error,
                reply: None,
            });
        };
        if Some(run.agent.as_str()) != message.recipient.as_deref() {
            return refusal(format!(
                "authorship violation: delivery run belongs to {}, not recipient {}",
                repr_str(&run.agent),
                repr_opt(message.recipient.as_deref())
            ));
        }
        let reply = build_reply(&message, &run, &output, reply_type);
        let saved = self.send_reply(store, &message, &run, reply, reply_type, max_thread_depth)?;
        Ok(DeliveryReply {
            run: Some(run),
            error: None,
            reply: Some(saved),
        })
    }

    /// Crash-recovery path for an already-delivered message.
    #[expect(
        clippy::too_many_arguments,
        reason = "the reference recovery signature"
    )]
    async fn recover(
        &self,
        store: &mut Store,
        message: &Message,
        marker: &EventLogEntry,
        reply_type: MessageType,
        max_thread_depth: usize,
        context: &DeliveryContext,
        prepared: Option<PreparedRecipient>,
    ) -> Result<DeliveryReply, DeliveryError> {
        let conn = store.conn();
        let Some(run_id) = marker
            .references
            .iter()
            .find_map(|r| r.strip_prefix("run:"))
        else {
            return refusal(format!(
                "corrupt delivery marker seq={}: missing run reference",
                marker.sequence.map_or("None".to_owned(), |s| s.to_string())
            ));
        };
        let Some(mut run) = rows::load_run(conn, run_id)? else {
            return refusal(format!("delivery run '{run_id}' not found in store"));
        };
        if self.stage.is_some() {
            let only = |prefix: &str, expected: String| {
                let refs: Vec<&String> = marker
                    .references
                    .iter()
                    .filter(|r| r.starts_with(prefix))
                    .collect();
                refs.len() == 1 && *refs[0] == expected
            };
            if Some(run.agent.as_str()) != message.recipient.as_deref()
                || run.role.as_str() != role_for(message)?.as_str()
                || run.task_id != message.task_id
                || marker.sender.as_deref() != Some(DELIVERY_SENDER)
                || marker.recipient != message.recipient
                || !only("run:", format!("run:{}", run.id))
                || !only("message:", format!("message:{}", message.id))
            {
                return stage_refusal("stage delivery binding has contradictory provenance");
            }
        }
        if !marker
            .references
            .contains(&format!("message:{}", message.id))
            || !marker.references.contains(&format!("run:{}", run.id))
        {
            return refusal("corrupt causal provenance: marker references mismatch".to_owned());
        }
        if run.status == RunStatus::Running {
            return Err(DeliveryError::Pending(format!(
                "delivery run '{}' for message '{}' is still in progress or incomplete",
                run.id, message.id
            )));
        }
        if run.status == RunStatus::Failed {
            // P7.4: a rejected resume may have continued on a fresh fallback
            // run, or still owe it after a crash before the fallback's Tx1.
            let mut fallback = fallback_run_for(conn, &message.id, &run.id)?;
            if fallback.is_none() && resume_rejection_proven(conn, &run)? {
                fallback = Some(
                    self.continue_fallback(store, message, &run, context, prepared)
                        .await?,
                );
            }
            let conn = store.conn();
            let Some(fallback) = fallback else {
                let error = error_for_failed_run(conn, &run)?;
                return Ok(DeliveryReply {
                    run: Some(run),
                    error: Some(error),
                    reply: None,
                });
            };
            match fallback.status {
                RunStatus::Running => {
                    return Err(DeliveryError::Pending(format!(
                        "fallback delivery run '{}' for message '{}' is still in progress or incomplete",
                        fallback.id, message.id
                    )));
                }
                RunStatus::Failed => {
                    let error = error_for_failed_run(conn, &fallback)?;
                    return Ok(DeliveryReply {
                        run: Some(fallback),
                        error: Some(error),
                        reply: None,
                    });
                }
                RunStatus::Succeeded => run = fallback,
                other => {
                    return refusal(format!(
                        "fallback delivery run '{}' in unhandled status '{other}'",
                        fallback.id
                    ));
                }
            }
        }
        let conn = store.conn();
        if run.status != RunStatus::Succeeded {
            return refusal(format!(
                "delivery run '{}' in unhandled status '{}'",
                run.id, run.status
            ));
        }
        let output = rows::artifacts_for_run_kind(conn, &run.id, ArtifactKind::RunOutput)?
            .into_iter()
            .next()
            .and_then(|a| a.content)
            .unwrap_or_default();

        let existing: Vec<Message> = rows::replies_to(conn, &message.id)?
            .into_iter()
            .filter(|m| m.run_id.as_deref() == Some(run.id.as_str()))
            .collect();
        if let Some(first) = existing.first() {
            let reply = existing_reply_for_type(first, reply_type)?;
            marker_admits_reply_type(marker, reply_type)?;
            self.check_stage_message(&reply)?;
            if self.stage.is_some()
                && (Some(reply.sender.as_str()) != message.recipient.as_deref()
                    || reply.recipient.as_deref() != Some(message.sender.as_str())
                    || reply.blocking)
            {
                return stage_refusal("existing stage reply contradicts its parent");
            }
            return Ok(DeliveryReply {
                run: Some(run),
                error: None,
                reply: Some(reply),
            });
        }
        if Some(run.agent.as_str()) != message.recipient.as_deref() {
            return refusal(format!(
                "authorship violation: delivery run belongs to {}, not recipient {}",
                repr_str(&run.agent),
                repr_opt(message.recipient.as_deref())
            ));
        }
        if self.gate.is_some() && !marker_admits_reply_type(marker, reply_type)? {
            let role = role_for(message)?;
            self.check_reply_edge(conn, message, reply_type, role)?;
        }
        let reply = build_reply(message, &run, &output, reply_type);
        let saved = self.send_reply(store, message, &run, reply, reply_type, max_thread_depth)?;
        Ok(DeliveryReply {
            run: Some(run),
            error: None,
            reply: Some(saved),
        })
    }

    fn send_reply(
        &self,
        store: &mut Store,
        parent: &Message,
        run: &Run,
        reply: Message,
        reply_type: MessageType,
        max_thread_depth: usize,
    ) -> Result<Message, DeliveryError> {
        match self.bus.send(store, reply, max_thread_depth) {
            Ok(saved) => Ok(saved),
            // A concurrent materialization won the unique (reply_to, run)
            // index: return the committed reply.
            Err(BusError::Store(StoreError::Sqlite(err)))
                if err.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) =>
            {
                let existing = rows::replies_to(store.conn(), &parent.id)?
                    .into_iter()
                    .find(|m| m.run_id.as_deref() == Some(run.id.as_str()));
                match existing {
                    Some(reply) => existing_reply_for_type(&reply, reply_type),
                    None => Err(DeliveryError::Store(StoreError::Sqlite(err))),
                }
            }
            Err(err) => Err(err.into()),
        }
    }

    /// Admit a fresh delivery's prospective reply before provider I/O.
    fn check_reply_edge(
        &self,
        conn: &Connection,
        message: &Message,
        reply_type: MessageType,
        delivery_role: AgentRole,
    ) -> Result<(), DeliveryError> {
        let Some(gate) = self.gate else {
            return Ok(());
        };
        let mut author_role = None;
        if !message.sender.starts_with("human:") && !message.sender.starts_with("ratchet:") {
            let Some(run_id) = message.run_id.as_deref() else {
                return refusal(format!(
                    "bare sender {} has no authorship Run; policy reply admission requires persisted role provenance",
                    repr_str(&message.sender)
                ));
            };
            let Some(author) = rows::load_run(conn, run_id)? else {
                return refusal(format!(
                    "authorship Run {} for sender {} does not exist",
                    repr_str(run_id),
                    repr_str(&message.sender)
                ));
            };
            if author.agent != message.sender {
                return refusal(format!(
                    "authorship Run {} belongs to {}, not sender {}",
                    repr_str(run_id),
                    repr_str(&author.agent),
                    repr_str(&message.sender)
                ));
            }
            author_role = Some(author.role);
        }
        let recipient = principal_for_sender(&message.sender, author_role.map(AgentRole::as_str))
            .map_err(|e| {
            DeliveryError::Refusal(format!("invalid sender policy provenance: {e}"))
        })?;
        let envelope = PolicyEnvelope {
            sender: ratchet_domain::policy::Principal::Role(delivery_role),
            recipient,
            kind: reply_type,
            blocking: false,
            room_id: message.room_id.clone(),
            task_id: message.task_id.clone(),
        };
        if let Some(stage) = self.stage {
            stage.check_edge(&envelope).map_err(policy)?;
        }
        gate.check_edge(&envelope)
            .map_err(|e| DeliveryError::Bus(BusError::Policy(e)))
    }

    /// Bind `message` to a fresh recipient run and execute it. Returns the
    /// run and its output (`None` when the run failed, with the error).
    async fn deliver(
        &self,
        store: &mut Store,
        message: &Message,
        admitted: Option<MessageType>,
        context: &DeliveryContext,
        prepared: Option<PreparedRecipient>,
    ) -> Result<(Run, Option<String>, Option<String>), DeliveryError> {
        self.check_stage_message(message)?;
        if let (Some(stage), Some(gate)) = (self.stage, self.gate) {
            let author = validate_authorship(store.conn(), message)?;
            let envelope = policy_envelope(store.conn(), message, author.as_ref())?;
            stage.check_edge(&envelope).map_err(policy)?;
            gate.check_edge(&envelope).map_err(policy)?;
        }
        let recipient = deliverable_recipient(message)?;
        let role = role_for(message)?;
        let PreparedRecipient { agent, model, .. } = self.recipient(&recipient, prepared)?;
        if let Some(reference) = &context.resume_session_ref {
            validate_resume_ref(agent.as_ref(), &recipient, reference)?;
        }
        let request = AgentRequest {
            task_id: message.task_id.clone(),
            room_id: message.room_id.clone(),
            resume_session_ref: context.resume_session_ref.clone(),
            ..AgentRequest::new(
                format!("{}{}", envelope(message), context.prompt_suffix),
                role,
            )
        };
        let gate = self.gate;
        let stage = self.stage;
        let hook = |conn: &Connection, run: &Run, _: &ratchet_domain::records::Artifact| {
            require_room_fence(conn, message)?;
            if !deliveries_for_message(conn, &message.id)?.is_empty() {
                return Err(DeliveryError::Duplicate(format!(
                    "message '{}' is already bound to a run — at-most-once delivery initiation (frozen plan D13); redelivery/retry semantics are P4.4+ work",
                    message.id
                )));
            }
            if let Some(gate) = gate {
                gate.check_turn_budget(
                    conn,
                    message.room_id.as_deref(),
                    message.task_id.as_deref(),
                )?;
                if let Some(stage) = stage {
                    stage.check_turn_budget(conn)?;
                }
            }
            Ok(vec![binding_marker(message, run, admitted)])
        };
        let mut outcome = run_ask_bound(
            store,
            agent.as_ref(),
            &request,
            model.clone(),
            Some(&recipient),
            Some(&hook),
        )
        .await
        .map_err(ask_error)?;
        if context.resume_session_ref.is_some()
            && outcome.response.is_none()
            && outcome
                .cause
                .as_ref()
                .is_some_and(|c| c.kind == AgentErrorKind::SessionResumeUnavailable)
        {
            // P7.4 honest fallback: the runner positively rejected the
            // handle; exactly one fresh run continues the same initiation.
            let fallback_request = AgentRequest {
                prompt: format!("{}{}", envelope(message), context.fallback_suffix()),
                resume_session_ref: None,
                ..request
            };
            let prior = outcome.run.clone();
            let hook = fallback_hook(message, &prior);
            outcome = match run_ask_bound(
                store,
                agent.as_ref(),
                &fallback_request,
                model,
                Some(&recipient),
                Some(&hook),
            )
            .await
            .map_err(ask_error)
            {
                Err(DeliveryError::DuplicateFallback(_)) => {
                    return Err(DeliveryError::Pending(format!(
                        "message '{}' continuation was bound to a fallback run by a concurrent recovery — re-invoke to resolve its outcome",
                        message.id
                    )));
                }
                other => other?,
            };
        }
        let output = outcome.response.map(|r| r.output);
        Ok((outcome.run, output, outcome.error))
    }

    /// The prepared recipient when it is this one, else a freshly built
    /// read-only instance.
    fn recipient(
        &self,
        recipient: &str,
        prepared: Option<PreparedRecipient>,
    ) -> Result<PreparedRecipient, DeliveryError> {
        if let Some(prepared) = prepared.filter(|p| p.name == recipient) {
            return Ok(prepared);
        }
        prepare_recipient(self.factory, recipient)
    }

    /// Run the owed one-time fresh fallback of a proven resume rejection;
    /// a concurrent recovery's committed fallback wins.
    async fn continue_fallback(
        &self,
        store: &mut Store,
        message: &Message,
        prior: &Run,
        context: &DeliveryContext,
        prepared: Option<PreparedRecipient>,
    ) -> Result<Run, DeliveryError> {
        let recipient = deliverable_recipient(message)?;
        let PreparedRecipient { agent, model, .. } = self.recipient(&recipient, prepared)?;
        let request = AgentRequest {
            task_id: message.task_id.clone(),
            room_id: message.room_id.clone(),
            ..AgentRequest::new(
                format!("{}{}", envelope(message), context.fallback_suffix()),
                role_for(message)?,
            )
        };
        let hook = fallback_hook(message, prior);
        match run_ask_bound(
            store,
            agent.as_ref(),
            &request,
            model,
            Some(&recipient),
            Some(&hook),
        )
        .await
        .map_err(ask_error)
        {
            Ok(outcome) => Ok(outcome.run),
            Err(DeliveryError::DuplicateFallback(_)) => {
                fallback_run_for(store.conn(), &message.id, &prior.id)?.ok_or_else(|| {
                    DeliveryError::Refusal(format!(
                        "corrupt delivery state: fallback veto for message '{}' but no committed fallback binding exists",
                        message.id
                    ))
                })
            }
            Err(err) => Err(err),
        }
    }
}

impl MessageDelivery<'_> {
    /// Stage records must carry the active stage's identity; unscoped
    /// delivery refuses stage-tagged traffic.
    fn check_stage_message(&self, message: &Message) -> Result<(), DeliveryError> {
        match self.stage {
            Some(stage) => stage
                .check_record(
                    message.room_id.as_deref(),
                    message.task_id.as_deref(),
                    message.stage_key.as_deref(),
                    false,
                )
                .map_err(policy),
            None if message.stage_key.is_some() => {
                stage_refusal("unscoped delivery refuses stage-tagged traffic")
            }
            None => Ok(()),
        }
    }
}

/// The idempotent reply, only when it matches its admission.
fn existing_reply_for_type(
    reply: &Message,
    requested: MessageType,
) -> Result<Message, DeliveryError> {
    if reply.kind != requested {
        return refusal(format!(
            "existing reply type '{}' does not match requested reply type '{requested}'",
            reply.kind
        ));
    }
    if reply.blocking {
        return refusal("existing delivery-bound reply must be non-blocking".to_owned());
    }
    Ok(reply.clone())
}

/// Typed admission presence; contradictory marker claims are refused.
fn marker_admits_reply_type(
    marker: &EventLogEntry,
    reply_type: MessageType,
) -> Result<bool, DeliveryError> {
    let admissions: Vec<&String> = marker
        .references
        .iter()
        .filter(|r| r.starts_with(REPLY_ADMISSION_REFERENCE_PREFIX))
        .collect();
    if admissions.is_empty() {
        return Ok(false);
    }
    if admissions.len() == 1 && *admissions[0] == reply_admission_reference(reply_type) {
        return Ok(true);
    }
    let admitted: Vec<String> = admissions
        .iter()
        .map(|r| repr_str(&r[REPLY_ADMISSION_REFERENCE_PREFIX.len()..]))
        .collect();
    refusal(format!(
        "delivery marker at sequence {} admitted reply type {}, not reply type {}",
        marker.sequence.map_or("None".to_owned(), |s| s.to_string()),
        admitted.join(", "),
        repr_str(reply_type.as_str())
    ))
}

/// The sanitized failure text of a failed delivery run.
fn error_for_failed_run(conn: &Connection, run: &Run) -> Result<String, StoreError> {
    let run_ref = format!("run:{}", run.id);
    let prefix = format!("agent '{}' failed: ", run.agent);
    Ok(rows::events_of_type(conn, EventType::AgentRunFinished)?
        .into_iter()
        .rev()
        .find(|e| e.references.contains(&run_ref))
        .map_or_else(
            || "delivery run failed".to_owned(),
            |e| {
                e.content
                    .strip_prefix(&prefix)
                    .map_or(e.content.clone(), str::to_owned)
            },
        ))
}

impl From<DeliveryError> for crate::BuildError {
    fn from(err: DeliveryError) -> Self {
        match err {
            DeliveryError::Store(err) => crate::BuildError::Store(err),
            other => crate::BuildError::Refusal {
                code: None,
                message: other.to_string(),
            },
        }
    }
}

/// Build the read-only delivery instance of `recipient` and its model
/// (reference `_construct_recipient`).
pub fn prepare_recipient(
    factory: &dyn AgentFactory,
    recipient: &str,
) -> Result<PreparedRecipient, DeliveryError> {
    let build_error = |reason: String| {
        DeliveryError::Refusal(format!("recipient '{recipient}' cannot be built: {reason}"))
    };
    let agent = factory.build_read_only(recipient).map_err(build_error)?;
    let model = factory.model_of(recipient).map_err(build_error)?;
    Ok(PreparedRecipient {
        name: recipient.to_owned(),
        agent,
        model,
    })
}

fn ask_error(err: AskError<DeliveryError>) -> DeliveryError {
    match err {
        AskError::Store(err) => DeliveryError::Store(err),
        AskError::Hook(err) => err,
    }
}

/// The persisted Room's OPEN fence, re-checked inside Tx1.
fn require_room_fence(conn: &Connection, message: &Message) -> Result<(), DeliveryError> {
    if let Some(room_id) = message.room_id.as_deref() {
        match crate::rooms::require_open_room(conn, room_id) {
            Ok(_) => {}
            Err(RoomError::Store(err)) => return Err(err.into()),
            Err(other) => return Err(DeliveryError::Room(other.to_string())),
        }
    }
    Ok(())
}

/// Pre-Tx1 resume validation: only a runner declaring `session_resume`
/// may resume, and the handle must pass the adapter's own shape check.
fn validate_resume_ref(
    agent: &dyn Agent,
    recipient: &str,
    session_ref: &str,
) -> Result<(), DeliveryError> {
    if agent.backend() != BackendType::Runner {
        return refusal(format!(
            "recipient '{recipient}' cannot resume an external session: API-family agents always run fresh from canonical records"
        ));
    }
    if !agent
        .capabilities()
        .contains(&RunnerCapability::SessionResume)
    {
        return refusal(format!(
            "recipient '{recipient}' does not declare session_resume — honest fresh run required"
        ));
    }
    agent
        .resume_arguments(session_ref)
        .map(|_| ())
        .map_err(|err| DeliveryError::Refusal(format!("invalid session reference: {err}")))
}

type FallbackHook<'a> = Box<
    dyn Fn(
            &Connection,
            &Run,
            &ratchet_domain::records::Artifact,
        ) -> Result<Vec<EventLogEntry>, DeliveryError>
        + 'a,
>;

/// The Tx1 hook of a fallback run: Room fence, one-fallback veto, and the
/// `MESSAGE_DELIVERY_FALLBACK` continuation marker.
fn fallback_hook<'a>(message: &'a Message, prior: &'a Run) -> FallbackHook<'a> {
    Box::new(move |conn, run, _| {
        require_room_fence(conn, message)?;
        let message_ref = format!("message:{}", message.id);
        if rows::events_of_type(conn, EventType::MessageDeliveryFallback)?
            .iter()
            .any(|e| e.references.contains(&message_ref))
        {
            return Err(DeliveryError::DuplicateFallback(format!(
                "message '{}' already has a continuation fallback bound — one fresh run completes a rejected resume, never two",
                message.id
            )));
        }
        Ok(vec![fallback_marker(message, run, prior)])
    })
}

/// P7.4 continuation marker: same initiation, fresh fallback run.
fn fallback_marker(message: &Message, run: &Run, prior: &Run) -> EventLogEntry {
    let role_note = message
        .recipient_role
        .as_deref()
        .filter(|r| !r.is_empty())
        .map(|r| format!(" via role '{r}'"))
        .unwrap_or_default();
    let mut references = vec![
        format!("message:{}", message.id),
        format!("run:{}", run.id),
        format!("prior_run:{}", prior.id),
    ];
    if let Some(room) = message.room_id.as_deref().filter(|r| !r.is_empty()) {
        references.push(format!("room:{room}"));
    }
    if let Some(task) = message.task_id.as_deref().filter(|t| !t.is_empty()) {
        references.push(format!("task:{task}"));
    }
    let mut entry = EventLogEntry::new(
        EventType::MessageDeliveryFallback,
        format!(
            "{} from {} to {}{role_note} continued on fresh run {} after session-continuation rejection on run {}",
            message.kind,
            message.sender,
            message.recipient.as_deref().unwrap_or("None"),
            run.id,
            prior.id
        ),
        references,
    );
    entry.stage_key = message.stage_key.clone();
    entry.room_id = message.room_id.clone();
    entry.task_id = message.task_id.clone();
    entry.sender = Some(DELIVERY_SENDER.to_owned());
    entry.recipient = message.recipient.clone();
    entry
}

/// The fallback run bound to a failed resume attempt, if one committed.
fn fallback_run_for(
    conn: &Connection,
    message_id: &str,
    prior_run_id: &str,
) -> Result<Option<Run>, StoreError> {
    let message_ref = format!("message:{message_id}");
    let prior_ref = format!("prior_run:{prior_run_id}");
    for entry in rows::events_of_type(conn, EventType::MessageDeliveryFallback)? {
        if !entry.references.contains(&message_ref) || !entry.references.contains(&prior_ref) {
            continue;
        }
        return match entry.references.iter().find_map(|r| r.strip_prefix("run:")) {
            Some(run_id) => rows::load_run(conn, run_id),
            None => Ok(None),
        };
    }
    Ok(None)
}

/// Durable proof that a failed run's one-time fallback is still owed.
fn resume_rejection_proven(conn: &Connection, run: &Run) -> Result<bool, StoreError> {
    let run_ref = format!("run:{}", run.id);
    Ok(
        rows::events_of_type(conn, EventType::RunSessionResumeRejected)?
            .iter()
            .any(|e| e.references.contains(&run_ref)),
    )
}
