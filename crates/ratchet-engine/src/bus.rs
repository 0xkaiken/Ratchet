//! Conversation bus core (reference `ratchet/core/bus.py`, SPEC §9; App.
//! D.5–D.8): the single write path for inter-agent traffic. It validates,
//! then persists a `Message` row and its `MESSAGE_SENT` marker in one
//! transaction; every rejection happens before persistence.
//!
//! Also the config-backed role resolver (reference `ratchet/core/resolver.py`)
//! and the ledger-backed policy gate (reference
//! `SqliteCommunicationPolicyGate`).

use ratchet_domain::policy::{
    CommunicationPolicy, PolicyEnvelope, PolicyRefusal, REPLY_ADMISSION_REFERENCE_PREFIX,
    blocking_budget_exhausted, evaluate_edge, principal_for_recipient, principal_for_sender,
    reply_admission_reference, turn_budget_exhausted,
};
use ratchet_domain::pytext::{has_space, is_blank, repr_opt, repr_str};
use ratchet_domain::records::{EventLogEntry, EventType, Message, Run};
use ratchet_domain::vocab::MessageType;
use ratchet_store::records::insert_event;
use ratchet_store::{Store, StoreError, rows};
use rusqlite::Connection;

use crate::rooms::RoomError;
use crate::stage::StageAdmission;

/// Frozen content bound, enforced as a rejection — never truncation.
pub const MESSAGE_CONTENT_CAP_CHARS: usize = 50_000;

/// Protocol-independent hard thread depth ceiling (P4.3 D12).
pub const DEFAULT_MAX_THREAD_DEPTH: usize = 10;

/// Why the bus refused a message (reference `MessageRejected` family).
#[derive(Debug, thiserror::Error)]
pub enum BusError {
    #[error("{0}")]
    Rejected(String),
    /// Reply linkage or pairing (reference `ReplyRejected` and subclasses).
    #[error("{0}")]
    Reply(String),
    /// Reference `RoundTripLimitExceeded`.
    #[error("{0}")]
    RoundTrip(String),
    #[error("{0}")]
    Policy(PolicyRefusal),
    /// A Room-scoped write to a closed Room (reference `ClosedRoomError`).
    #[error("{0}")]
    RoomClosed(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

fn stage_refusal<T>(message: &str) -> Result<T, BusError> {
    Err(BusError::Policy(PolicyRefusal::StageContext(
        message.to_owned(),
    )))
}

fn rejected<T>(message: String) -> Result<T, BusError> {
    Err(BusError::Rejected(message))
}

/// Deterministic role → logical-agent mapping over `ratchet.yaml` data.
#[derive(Debug, Clone, Default)]
pub struct RoleResolver {
    mapping: Vec<(String, String)>,
    known: Vec<String>,
}

impl RoleResolver {
    pub fn new(mapping: Vec<(String, String)>, known_agents: Vec<String>) -> RoleResolver {
        RoleResolver {
            mapping,
            known: known_agents,
        }
    }

    pub fn resolve_role(&self, role: &str) -> Option<&str> {
        self.mapping
            .iter()
            .find(|(r, _)| r == role)
            .map(|(_, agent)| agent.as_str())
    }

    pub fn knows_agent(&self, name: &str) -> bool {
        self.known.iter().any(|k| k == name)
    }
}

/// A frozen policy bound to the ledger for its budget counts.
#[derive(Debug, Clone, Default)]
pub struct PolicyGate {
    pub policy: CommunicationPolicy,
}

impl PolicyGate {
    pub fn check_edge(&self, envelope: &PolicyEnvelope) -> Result<(), PolicyRefusal> {
        evaluate_edge(&self.policy, envelope)
    }

    pub fn check_turn_budget(
        &self,
        conn: &Connection,
        room_id: Option<&str>,
        task_id: Option<&str>,
    ) -> Result<(), BusError> {
        let used =
            rows::count_events_in_scope(conn, EventType::MessageDelivered, room_id, task_id)?;
        let limit = self.policy.budgets.max_agent_turns;
        if used >= limit {
            return Err(BusError::Policy(turn_budget_exhausted(
                room_id, task_id, used, limit,
            )));
        }
        Ok(())
    }

    pub fn check_blocking_budget(
        &self,
        conn: &Connection,
        room_id: Option<&str>,
        task_id: Option<&str>,
    ) -> Result<(), BusError> {
        let used = rows::blocking_senders_in_scope(conn, room_id, task_id)?
            .iter()
            .filter(|s| !s.starts_with("human:"))
            .count() as i64;
        let limit = self.policy.budgets.max_blocking_messages;
        if used >= limit {
            return Err(BusError::Policy(blocking_budget_exhausted(
                room_id, task_id, used, limit,
            )));
        }
        Ok(())
    }
}

/// A logical identity is non-empty and whitespace-free.
fn identity_is_valid(name: &str) -> bool {
    !name.is_empty() && !has_space(name)
}

const ALLOWED_PREFIXES: [&str; 2] = ["human:", "ratchet:"];

fn has_allowed_prefix(identity: &str) -> bool {
    ALLOWED_PREFIXES.iter().any(|p| identity.starts_with(p))
}

/// Validates and persists typed messages; reads them back.
#[derive(Debug, Clone, Copy)]
pub struct ConversationBus<'a> {
    pub resolver: Option<&'a RoleResolver>,
    pub gate: Option<&'a PolicyGate>,
    /// The active protocol stage; stage traffic is stamped and admitted
    /// against its schedule.
    pub stage: Option<&'a StageAdmission>,
}

impl<'a> ConversationBus<'a> {
    pub fn new(resolver: Option<&'a RoleResolver>, gate: Option<&'a PolicyGate>) -> Self {
        ConversationBus {
            resolver,
            gate,
            stage: None,
        }
    }

    /// A bus bound to one stage occurrence (requires a gate).
    pub fn staged(
        resolver: &'a RoleResolver,
        gate: &'a PolicyGate,
        stage: &'a StageAdmission,
    ) -> Self {
        ConversationBus {
            resolver: Some(resolver),
            gate: Some(gate),
            stage: Some(stage),
        }
    }

    /// Validate, then persist message + `MESSAGE_SENT` marker atomically.
    /// Returns the message with its final addressing.
    pub fn send(
        &self,
        store: &mut Store,
        message: Message,
        max_thread_depth: usize,
    ) -> Result<Message, BusError> {
        let validated = self.validate(store.conn(), message, max_thread_depth)?;
        store.try_transaction(|conn| {
            // The open-Room fence shares the transaction with the inserts,
            // so a concurrent close serializes wholly before or after.
            if let Some(room_id) = validated.room_id.as_deref() {
                match crate::rooms::require_open_room(conn, room_id) {
                    Ok(_) | Err(RoomError::Lookup(_)) => {}
                    Err(RoomError::Store(err)) => return Err(err.into()),
                    Err(other) => return Err(BusError::RoomClosed(other.to_string())),
                }
            }
            if let Some(gate) = self.gate
                && validated.blocking
                && !validated.sender.starts_with("human:")
            {
                gate.check_blocking_budget(
                    conn,
                    validated.room_id.as_deref(),
                    validated.task_id.as_deref(),
                )?;
                if let Some(stage) = self.stage {
                    stage.check_blocking_budget(conn)?;
                }
            }
            rows::insert_message(conn, &validated)?;
            insert_event(conn, &marker_for(&validated))?;
            Ok(validated)
        })
    }

    fn validate(
        &self,
        conn: &Connection,
        mut message: Message,
        max_thread_depth: usize,
    ) -> Result<Message, BusError> {
        if let Some(stage) = self.stage {
            stage
                .check_record(
                    message.room_id.as_deref(),
                    message.task_id.as_deref(),
                    message.stage_key.as_deref(),
                    true,
                )
                .map_err(BusError::Policy)?;
            message.stage_key = Some(stage.stage_key.clone());
        } else if message.stage_key.is_some() {
            return stage_refusal("unscoped bus refuses stage-tagged traffic");
        }
        if message.room_id.is_none() && message.task_id.is_none() {
            return rejected("message must carry a room_id and/or a task_id".to_owned());
        }
        self.validate_sender(&message.sender)?;
        let authorship_run = validate_authorship(conn, &message)?;

        if let Some(role) = message.recipient_role.clone() {
            if !identity_is_valid(&role) {
                return rejected(format!("invalid role address {}", repr_str(&role)));
            }
            if message.recipient.is_some() {
                return rejected(
                    "recipient_role is resolved by the bus — do not pre-fill recipient".to_owned(),
                );
            }
            message.recipient = Some(self.resolve_role(&role)?);
        } else if let Some(recipient) = &message.recipient {
            if recipient.contains(':') && !has_allowed_prefix(recipient) {
                return rejected(format!(
                    "recipient {} must be a bare logical-agent identity or use the human: / ratchet: conventions",
                    repr_str(recipient)
                ));
            }
            if !identity_is_valid(recipient) {
                return rejected(format!("invalid recipient {}", repr_str(recipient)));
            }
        }

        if message.recipient.is_none() && message.recipient_role.is_none() {
            return rejected(
                "broadcast is denied in P4.1 — address a logical agent directly or via role"
                    .to_owned(),
            );
        }
        if !message.sender.contains(':') && message.recipient.as_deref() == Some(&message.sender) {
            return rejected(format!(
                "self-send denied: sender and recipient are the same logical agent ({})",
                repr_str(&message.sender)
            ));
        }
        if message.kind == MessageType::System && !message.sender.starts_with("ratchet:") {
            return rejected(format!(
                "MessageType.SYSTEM is reserved for 'ratchet:*' senders; sender {} may not author it",
                repr_str(&message.sender)
            ));
        }
        if message.blocking && !message.kind.is_blocking_capable() {
            return rejected(format!(
                "message type '{}' cannot carry blocking=True",
                message.kind
            ));
        }
        if is_blank(&message.content) {
            return rejected("message content must not be empty".to_owned());
        }
        if message.content.chars().count() > MESSAGE_CONTENT_CAP_CHARS {
            return rejected(format!(
                "message content exceeds the {MESSAGE_CONTENT_CAP_CHARS} character bound — rejected, not truncated"
            ));
        }
        if message.references.iter().any(|r| is_blank(r)) {
            return rejected("references must be non-empty strings".to_owned());
        }
        if message.reply_to_id.is_some() {
            self.validate_reply(conn, &message, max_thread_depth)?;
        }
        let delivery_bound = is_delivery_bound_reply(conn, &message)?;
        if let Some(stage) = self.stage
            && !delivery_bound
        {
            let envelope = policy_envelope(conn, &message, authorship_run.as_ref())?;
            stage.check_edge(&envelope).map_err(BusError::Policy)?;
        }
        if let (Some(gate), Some(run)) = (self.gate, &authorship_run)
            && !delivery_bound
        {
            let envelope = policy_envelope(conn, &message, Some(run))?;
            gate.check_edge(&envelope).map_err(BusError::Policy)?;
        }
        Ok(message)
    }

    fn validate_sender(&self, sender: &str) -> Result<(), BusError> {
        if !identity_is_valid(sender) {
            return rejected(format!("invalid sender {}", repr_str(sender)));
        }
        if sender.contains(':') {
            if !has_allowed_prefix(sender) {
                return rejected(format!(
                    "sender {} must be a bare logical-agent identity or use the human: / ratchet: conventions",
                    repr_str(sender)
                ));
            }
            return Ok(());
        }
        if let Some(resolver) = self.resolver
            && !resolver.knows_agent(sender)
        {
            return rejected(format!("unknown logical agent sender {}", repr_str(sender)));
        }
        Ok(())
    }

    fn resolve_role(&self, role: &str) -> Result<String, BusError> {
        let Some(resolver) = self.resolver else {
            return rejected(format!(
                "role-addressed message to '{role}' rejected: no resolver configured"
            ));
        };
        match resolver.resolve_role(role) {
            Some(agent) if identity_is_valid(agent) => Ok(agent.to_owned()),
            _ => rejected(format!("unresolved role address '{role}'")),
        }
    }

    fn validate_reply(
        &self,
        conn: &Connection,
        message: &Message,
        max_thread_depth: usize,
    ) -> Result<(), BusError> {
        let parent_id = message.reply_to_id.as_deref().unwrap_or_default();
        let Some(parent) = rows::load_message(conn, parent_id)? else {
            return Err(BusError::Reply(format!(
                "parent message {} not found",
                repr_str(parent_id)
            )));
        };
        if message.stage_key != parent.stage_key {
            return stage_refusal(
                "reply stage must match its parent; use references across stages",
            );
        }
        if message.room_id != parent.room_id || message.task_id != parent.task_id {
            return Err(BusError::Reply(format!(
                "reply scope (room={}, task={}) must exactly match parent scope (room={}, task={})",
                repr_opt(message.room_id.as_deref()),
                repr_opt(message.task_id.as_deref()),
                repr_opt(parent.room_id.as_deref()),
                repr_opt(parent.task_id.as_deref()),
            )));
        }
        if message.recipient.as_deref() != Some(parent.sender.as_str()) {
            return Err(BusError::Reply(format!(
                "reply recipient {} must match parent sender {}",
                repr_opt(message.recipient.as_deref()),
                repr_str(&parent.sender)
            )));
        }
        if Some(message.sender.as_str()) != parent.recipient.as_deref() {
            return Err(BusError::Reply(format!(
                "reply sender {} must match parent recipient {}",
                repr_str(&message.sender),
                repr_opt(parent.recipient.as_deref())
            )));
        }
        preflight_reply_depth(conn, &parent, max_thread_depth)?;
        Ok(())
    }
}

/// Strict authorship (P4.2 D1): a bare sender carries the `run_id` of the
/// Run that authored it; `human:`/`ratchet:` senders carry none.
pub fn validate_authorship(conn: &Connection, message: &Message) -> Result<Option<Run>, BusError> {
    if message.sender.contains(':') {
        if message.run_id.is_some() {
            return rejected(format!(
                "prefix sender {} must not carry run_id — authorship provenance is agent-only; cite runs via generic references instead",
                repr_str(&message.sender)
            ));
        }
        return Ok(None);
    }
    let Some(run_id) = message.run_id.as_deref() else {
        return rejected(format!(
            "bare logical-agent sender {} requires run provenance: set run_id to the Run that authored this message (sender strings alone are claimed, not proven, authorship)",
            repr_str(&message.sender)
        ));
    };
    let Some(run) = rows::load_run(conn, run_id)? else {
        return rejected(format!(
            "run_id {} does not resolve to a Run",
            repr_str(run_id)
        ));
    };
    if run.agent != message.sender {
        return rejected(format!(
            "authorship mismatch: run {} belongs to agent {}, not sender {}",
            repr_str(run_id),
            repr_str(&run.agent),
            repr_str(&message.sender)
        ));
    }
    Ok(Some(run))
}

/// Policy vocabulary from the validated persisted facts.
pub fn policy_envelope(
    conn: &Connection,
    message: &Message,
    authorship_run: Option<&Run>,
) -> Result<PolicyEnvelope, BusError> {
    let invalid =
        |exc: String| BusError::Rejected(format!("invalid policy principal provenance: {exc}"));
    let sender = principal_for_sender(&message.sender, authorship_run.map(|r| r.role.as_str()))
        .map_err(invalid)?;
    let recipient = match &message.reply_to_id {
        None => principal_for_recipient(
            message.recipient.as_deref(),
            message.recipient_role.as_deref(),
        )
        .map_err(invalid)?,
        Some(parent_id) => {
            let Some(parent) = rows::load_message(conn, parent_id)? else {
                return Err(invalid(format!(
                    "reply parent {} is missing during policy evaluation",
                    repr_str(parent_id)
                )));
            };
            let mut parent_role = None;
            if !has_allowed_prefix(&parent.sender) {
                let Some(parent_run_id) = parent.run_id.as_deref() else {
                    return Err(invalid(format!(
                        "bare parent sender {} requires authorship Run provenance",
                        repr_str(&parent.sender)
                    )));
                };
                let Some(parent_run) = rows::load_run(conn, parent_run_id)? else {
                    return Err(invalid(format!(
                        "parent authorship Run {} does not exist",
                        repr_str(parent_run_id)
                    )));
                };
                if parent_run.agent != parent.sender {
                    return Err(invalid(format!(
                        "parent authorship Run {} belongs to {}, not sender {}",
                        repr_str(parent_run_id),
                        repr_str(&parent_run.agent),
                        repr_str(&parent.sender)
                    )));
                }
                parent_role = Some(parent_run.role.as_str());
            }
            principal_for_sender(&parent.sender, parent_role).map_err(invalid)?
        }
    };
    Ok(PolicyEnvelope {
        sender,
        recipient,
        kind: message.kind,
        blocking: message.blocking,
        room_id: message.room_id.clone(),
        task_id: message.task_id.clone(),
    })
}

/// Depth of a prospective reply to `parent`, with cycle and bound guards.
pub fn preflight_reply_depth(
    conn: &Connection,
    parent: &Message,
    max_thread_depth: usize,
) -> Result<usize, BusError> {
    let exceeded = |depth: usize| {
        BusError::RoundTrip(format!(
            "reply would reach depth {depth}, exceeding the maximum thread depth ceiling of {max_thread_depth}"
        ))
    };
    let mut seen = vec![parent.id.clone()];
    let mut depth = 1;
    let mut current = parent.clone();
    while let Some(next_id) = current.reply_to_id.clone() {
        if seen.contains(&next_id) {
            return Err(BusError::Reply(format!(
                "corrupt/cyclic reply ancestry detected at message {}",
                repr_str(&next_id)
            )));
        }
        seen.push(next_id.clone());
        let Some(ancestor) = rows::load_message(conn, &next_id)? else {
            return Err(BusError::Reply(format!(
                "broken ancestry: parent {} not found",
                repr_str(&next_id)
            )));
        };
        depth += 1;
        if depth > max_thread_depth {
            return Err(exceeded(depth));
        }
        current = ancestor;
    }
    if depth > max_thread_depth {
        return Err(exceeded(depth));
    }
    Ok(depth)
}

/// Exact typed admission of a delivery-bound reply; contradictory marker
/// claims are rejected.
fn is_delivery_bound_reply(conn: &Connection, message: &Message) -> Result<bool, BusError> {
    let (Some(parent_id), Some(run_id)) = (&message.reply_to_id, &message.run_id) else {
        return Ok(false);
    };
    let message_ref = format!("message:{parent_id}");
    let run_ref = format!("run:{run_id}");
    let admission_ref = reply_admission_reference(message.kind);
    for marker in rows::events_of_type(conn, EventType::MessageDelivered)? {
        if !(marker.references.contains(&message_ref)
            && marker.references.contains(&run_ref)
            && marker.room_id == message.room_id
            && marker.task_id == message.task_id)
        {
            continue;
        }
        if marker.stage_key != message.stage_key {
            return stage_refusal("delivery admission marker has a different stage key");
        }
        if message.stage_key.is_some() {
            let only = |prefix: &str, expected: &str| {
                let refs: Vec<&String> = marker
                    .references
                    .iter()
                    .filter(|r| r.starts_with(prefix))
                    .collect();
                refs.len() == 1 && refs[0] == expected
            };
            if marker.sender.as_deref() != Some(crate::delivery::DELIVERY_SENDER)
                || marker.recipient.as_deref() != Some(message.sender.as_str())
                || !only("message:", &message_ref)
                || !only("run:", &run_ref)
            {
                return stage_refusal("stage delivery marker has contradictory provenance");
            }
        }
        let admissions: Vec<&String> = marker
            .references
            .iter()
            .filter(|r| r.starts_with(REPLY_ADMISSION_REFERENCE_PREFIX))
            .collect();
        if admissions.is_empty() {
            continue;
        }
        if admissions.len() == 1 && *admissions[0] == admission_ref {
            if message.blocking {
                return rejected(
                    "delivery-bound reply materialization must be non-blocking".to_owned(),
                );
            }
            return Ok(true);
        }
        let admitted: Vec<String> = admissions
            .iter()
            .map(|r| repr_str(&r[REPLY_ADMISSION_REFERENCE_PREFIX.len()..]))
            .collect();
        return rejected(format!(
            "delivery marker at sequence {} admitted reply type {}, not materialized reply type {}",
            marker.sequence.map_or("None".to_owned(), |s| s.to_string()),
            admitted.join(", "),
            repr_str(message.kind.as_str())
        ));
    }
    Ok(false)
}

/// `MESSAGE_SENT` marker: bounded metadata and provenance refs, no payload.
fn marker_for(saved: &Message) -> EventLogEntry {
    let target = saved.recipient.as_deref().unwrap_or("room");
    let role_note = saved
        .recipient_role
        .as_deref()
        .filter(|r| !r.is_empty())
        .map(|r| format!(" via role '{r}'"))
        .unwrap_or_default();
    let blocking_note = if saved.blocking { " (blocking)" } else { "" };
    let mut references = vec![format!("message:{}", saved.id)];
    if let Some(room) = saved.room_id.as_deref().filter(|r| !r.is_empty()) {
        references.push(format!("room:{room}"));
    }
    if let Some(task) = saved.task_id.as_deref().filter(|t| !t.is_empty()) {
        references.push(format!("task:{task}"));
    }
    let mut entry = EventLogEntry::new(
        EventType::MessageSent,
        format!(
            "{} from {} to {target}{role_note}{blocking_note}",
            saved.kind, saved.sender
        ),
        references,
    );
    entry.stage_key = saved.stage_key.clone();
    entry.room_id = saved.room_id.clone();
    entry.task_id = saved.task_id.clone();
    entry.sender = Some(saved.sender.clone());
    entry.recipient = saved.recipient.clone();
    entry
}

/// Canonical answering replies for a blocking signal message (P4.3 pair
/// semantics): linked, authored by the resolved recipient back to the
/// sender, non-blocking, of the parent type's answer type.
pub fn canonical_replies(conn: &Connection, message: &Message) -> Result<Vec<Message>, StoreError> {
    let Some(expected) = ratchet_domain::signal::reply_type_for_parent(message.kind) else {
        return Ok(Vec::new());
    };
    Ok(rows::replies_to(conn, &message.id)?
        .into_iter()
        .filter(|r| {
            r.kind == expected
                && Some(r.sender.as_str()) == message.recipient.as_deref()
                && r.recipient.as_deref() == Some(message.sender.as_str())
                && !r.blocking
        })
        .collect())
}
