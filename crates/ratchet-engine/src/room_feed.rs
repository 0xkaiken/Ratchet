//! The Room feed read model (reference `ratchet/core/room_feed.py`; SPEC §27
//! P4, App. D.1/D.11): chronological Room history composed from persisted
//! records, read-only.
//!
//! * every Room message maps one-to-one to a same-Room `MESSAGE_SENT`
//!   marker, whose sequence orders it while the message supplies the text;
//! * every Room-scoped canonical record (frozen or revised plan, decision,
//!   finding) has exactly one entry marker that renders the record once at
//!   its own sequence, never a later state of it;
//! * `DECISION_SUPERSEDED` transitions render at their own sequence and must
//!   agree with the canonical supersession edge;
//! * every other Room event renders directly.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ratchet_domain::pytext;
use ratchet_domain::records::{
    Artifact, ArtifactKind, Decision, DecisionStatus, EventLogEntry, EventType, Finding, Message,
};
use ratchet_store::{StoreError, rooms, rows};
use rusqlite::Connection;

/// One rendered Room-history item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedEntry {
    pub at: String,
    pub sequence: i64,
    /// `message`, `event` or `record`.
    pub origin: &'static str,
    /// `agent`, `human`, `ratchet` or `system`.
    pub source: &'static str,
    /// A message type, event type, or canonical record kind.
    pub kind: String,
    pub sender: Option<String>,
    pub recipient: Option<String>,
    pub text: String,
    pub references: Vec<String>,
    /// Stable tie-break id: `message:<id>`, `event:<seq>` or `record:<seq>`.
    pub entry_id: String,
    pub reply_to_id: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum FeedError {
    /// Persisted Room records and their markers do not correspond.
    #[error("{0}")]
    Integrity(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

fn integrity(message: String) -> FeedError {
    FeedError::Integrity(message)
}

const MAX_TEXT_CHARS: usize = 200;

/// Python `repr` of a marker's sequence (`None` never reaches here).
fn seq(event: &EventLogEntry) -> String {
    event
        .sequence
        .map_or_else(|| "None".to_owned(), |s| s.to_string())
}

fn message_source(sender: &str) -> &'static str {
    if sender.starts_with("human:") {
        "human"
    } else if sender.starts_with("ratchet:") {
        "ratchet"
    } else {
        "agent"
    }
}

fn from_message(message: &Message, sequence: i64) -> FeedEntry {
    FeedEntry {
        at: message.created_at.clone(),
        sequence,
        origin: "message",
        source: message_source(&message.sender),
        kind: message.kind.as_str().to_owned(),
        sender: Some(message.sender.clone()),
        recipient: message.recipient.clone(),
        text: message.content.clone(),
        references: message.references.clone(),
        entry_id: format!("message:{}", message.id),
        reply_to_id: message.reply_to_id.clone(),
    }
}

fn from_event(event: &EventLogEntry, sequence: i64) -> FeedEntry {
    FeedEntry {
        at: event.created_at.clone(),
        sequence,
        origin: "event",
        source: "system",
        kind: event.kind.as_str().to_owned(),
        sender: event.sender.clone(),
        recipient: event.recipient.clone(),
        text: event.content.clone(),
        references: event.references.clone(),
        entry_id: format!("event:{sequence}"),
        reply_to_id: None,
    }
}

/// The first non-blank line of a plan, heading marks dropped.
pub fn first_line(content: &str) -> String {
    for line in pytext::splitlines(content) {
        let stripped = pytext::strip(pytext::strip(&line).trim_start_matches('#'));
        if !stripped.is_empty() {
            return pytext::prefix(stripped, MAX_TEXT_CHARS);
        }
    }
    "(empty plan)".to_owned()
}

fn refs<'a>(event: &'a EventLogEntry, prefix: &str) -> Vec<&'a str> {
    event
        .references
        .iter()
        .filter_map(|r| r.strip_prefix(prefix))
        .collect()
}

fn record_entry(event: &EventLogEntry, sequence: i64, text: String, kind: &str) -> FeedEntry {
    FeedEntry {
        at: event.created_at.clone(),
        sequence,
        origin: "record",
        source: "ratchet",
        kind: kind.to_owned(),
        sender: event.sender.clone(),
        recipient: None,
        text,
        references: event.references.clone(),
        entry_id: format!("record:{sequence}"),
        reply_to_id: None,
    }
}

struct RoomRecords {
    plans: HashMap<String, Artifact>,
    decisions: HashMap<String, Decision>,
    findings: HashMap<String, Finding>,
    /// Insertion order, for the "unmarked record" checks.
    order: Vec<String>,
}

impl RoomRecords {
    fn load(conn: &Connection, room_id: &str) -> Result<RoomRecords, FeedError> {
        let plans = rows::artifacts_for_room_kind(conn, room_id, ArtifactKind::Plan)?;
        let decisions = rows::decisions_for_room(conn, room_id)?;
        let findings = rooms::findings_for_room(conn, room_id)?;
        let mut order: Vec<String> = plans.iter().map(|p| format!("plan:{}", p.id)).collect();
        order.extend(decisions.iter().map(|d| format!("decision:{}", d.id)));
        order.extend(findings.iter().map(|f| format!("finding:{}", f.id)));
        Ok(RoomRecords {
            plans: plans.into_iter().map(|p| (p.id.clone(), p)).collect(),
            decisions: decisions.into_iter().map(|d| (d.id.clone(), d)).collect(),
            findings: findings.into_iter().map(|f| (f.id.clone(), f)).collect(),
            order,
        })
    }
}

/// Validate and render the Room's canonical-record markers, by sequence.
fn record_entries(
    records: &RoomRecords,
    events: &[EventLogEntry],
) -> Result<BTreeMap<i64, FeedEntry>, FeedError> {
    let mut entries = BTreeMap::new();
    let mut marked: BTreeSet<String> = BTreeSet::new();
    for event in events {
        let is_entry = matches!(
            event.kind,
            EventType::RoomPlanFrozen
                | EventType::RoomPlanRevised
                | EventType::DecisionAccepted
                | EventType::DecisionRejected
                | EventType::FindingRecorded
        );
        if !is_entry && event.kind != EventType::DecisionSuperseded {
            continue;
        }
        let Some(sequence) = event.sequence else {
            return Err(integrity(
                "canonical record marker has no persisted sequence".to_owned(),
            ));
        };
        if event.kind == EventType::DecisionSuperseded {
            entries.insert(sequence, supersession_entry(event, sequence, records)?);
            continue;
        }
        let (record_ref, entry) = entry_for_marker(event, sequence, records)?;
        if !marked.insert(record_ref.clone()) {
            return Err(integrity(format!(
                "canonical Room record '{record_ref}' has duplicate entry markers"
            )));
        }
        entries.insert(sequence, entry);
    }
    for record in &records.order {
        if marked.contains(record) {
            continue;
        }
        let message = match record.split_once(':') {
            Some(("plan", id)) => format!(
                "Room plan artifact '{id}' has no ROOM_PLAN_FROZEN/ROOM_PLAN_REVISED marker"
            ),
            Some(("decision", id)) => {
                format!("Room decision '{id}' has no DECISION_ACCEPTED/REJECTED marker")
            }
            Some((_, id)) => format!("Room finding '{id}' has no FINDING_RECORDED marker"),
            None => unreachable!("record refs are kind:id"),
        };
        return Err(integrity(message));
    }
    Ok(entries)
}

fn entry_for_marker(
    event: &EventLogEntry,
    sequence: i64,
    records: &RoomRecords,
) -> Result<(String, FeedEntry), FeedError> {
    let kind = event.kind.as_str();
    let at = seq(event);
    match event.kind {
        EventType::RoomPlanFrozen | EventType::RoomPlanRevised => {
            let plan_refs = refs(event, "plan:");
            let [plan_id] = plan_refs.as_slice() else {
                return Err(integrity(format!(
                    "{kind} marker {at} must reference exactly one plan"
                )));
            };
            let Some(plan) = records.plans.get(*plan_id) else {
                return Err(integrity(format!(
                    "{kind} marker {at} references a foreign plan"
                )));
            };
            let line = first_line(plan.content.as_deref().unwrap_or_default());
            if event.kind == EventType::RoomPlanFrozen {
                if refs(event, "artifact:").len() != 1 || refs(event, "message:").len() != 1 {
                    return Err(integrity(format!(
                        "ROOM_PLAN_FROZEN marker {at} has a contradictory shape"
                    )));
                }
                return Ok((
                    format!("plan:{}", plan.id),
                    record_entry(
                        event,
                        sequence,
                        format!("plan frozen: {line}"),
                        "plan_frozen",
                    ),
                ));
            }
            let superseded = refs(event, "supersedes_plan:");
            if superseded.len() != 1 || !records.plans.contains_key(superseded[0]) {
                return Err(integrity(format!(
                    "ROOM_PLAN_REVISED marker {at} contradicts its predecessor"
                )));
            }
            if refs(event, "decision:").len() != 1 {
                return Err(integrity(format!(
                    "ROOM_PLAN_REVISED marker {at} has no decision provenance"
                )));
            }
            Ok((
                format!("plan:{}", plan.id),
                record_entry(
                    event,
                    sequence,
                    format!("plan revised: {line}"),
                    "plan_revised",
                ),
            ))
        }
        EventType::DecisionAccepted | EventType::DecisionRejected => {
            let decision_refs = refs(event, "decision:");
            let [decision_id] = decision_refs.as_slice() else {
                return Err(integrity(format!(
                    "{kind} marker {at} must reference exactly one decision"
                )));
            };
            let Some(decision) = records.decisions.get(*decision_id) else {
                return Err(integrity(format!(
                    "{kind} marker {at} references a foreign decision"
                )));
            };
            let state = if event.kind == EventType::DecisionAccepted {
                "accepted"
            } else {
                "rejected"
            };
            Ok((
                format!("decision:{}", decision.id),
                record_entry(
                    event,
                    sequence,
                    format!(
                        "{state}: {}",
                        pytext::prefix(&decision.statement, MAX_TEXT_CHARS)
                    ),
                    &format!("decision_{state}"),
                ),
            ))
        }
        _ => {
            let finding_refs = refs(event, "finding:");
            let [finding_id] = finding_refs.as_slice() else {
                return Err(integrity(format!(
                    "FINDING_RECORDED marker {at} must reference exactly one finding"
                )));
            };
            let Some(finding) = records.findings.get(*finding_id) else {
                return Err(integrity(format!(
                    "FINDING_RECORDED marker {at} references a foreign finding"
                )));
            };
            Ok((
                format!("finding:{}", finding.id),
                record_entry(
                    event,
                    sequence,
                    format!(
                        "{}: {}",
                        finding.severity,
                        pytext::prefix(&finding.title, MAX_TEXT_CHARS)
                    ),
                    "finding",
                ),
            ))
        }
    }
}

fn supersession_entry(
    event: &EventLogEntry,
    sequence: i64,
    records: &RoomRecords,
) -> Result<FeedEntry, FeedError> {
    let at = seq(event);
    let successors = refs(event, "decision:");
    let superseded = refs(event, "supersedes_decision:");
    let ([successor], [predecessor]) = (successors.as_slice(), superseded.as_slice()) else {
        return Err(integrity(format!(
            "DECISION_SUPERSEDED marker {at} has a contradictory shape"
        )));
    };
    let (Some(successor), Some(predecessor)) = (
        records.decisions.get(*successor),
        records.decisions.get(*predecessor),
    ) else {
        return Err(integrity(format!(
            "DECISION_SUPERSEDED marker {at} references a foreign decision"
        )));
    };
    if successor.supersedes_decision_id.as_deref() != Some(predecessor.id.as_str()) {
        return Err(integrity(format!(
            "DECISION_SUPERSEDED marker {at} contradicts the canonical edge"
        )));
    }
    if predecessor.status != DecisionStatus::Superseded {
        return Err(integrity(format!(
            "DECISION_SUPERSEDED marker {at} supersedes a live decision"
        )));
    }
    Ok(record_entry(
        event,
        sequence,
        format!("superseded by {}", successor.id),
        "decision_superseded",
    ))
}

/// Validate and compose the canonical event-sequence Room feed.
pub fn build_room_feed(conn: &Connection, room_id: &str) -> Result<Vec<FeedEntry>, FeedError> {
    let room_messages = rows::messages_for_room(conn, room_id)?;
    let events = rows::events_for_room(conn, room_id)?;
    let messages_by_id: HashMap<&str, &Message> =
        room_messages.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut marker_by_message: HashMap<String, i64> = HashMap::new();

    for marker in events.iter().filter(|e| e.kind == EventType::MessageSent) {
        let at = seq(marker);
        let message_refs = refs(marker, "message:");
        let [message_id] = message_refs.as_slice() else {
            return Err(integrity(format!(
                "MESSAGE_SENT marker {at} must reference exactly one Message"
            )));
        };
        let room_refs: Vec<&String> = marker
            .references
            .iter()
            .filter(|r| r.starts_with("room:"))
            .collect();
        if room_refs.len() != 1 || *room_refs[0] != format!("room:{room_id}") {
            return Err(integrity(format!(
                "MESSAGE_SENT marker {at} has contradictory Room references"
            )));
        }
        let Some(message) = rows::load_message(conn, message_id)? else {
            return Err(integrity(format!(
                "MESSAGE_SENT marker {at} references missing Message '{message_id}'"
            )));
        };
        if message.room_id.as_deref() != Some(room_id) || marker.room_id.as_deref() != Some(room_id)
        {
            return Err(integrity(format!(
                "MESSAGE_SENT marker {at} has contradictory Room scope"
            )));
        }
        if marker_by_message.contains_key(*message_id) {
            return Err(integrity(format!(
                "Message '{message_id}' has duplicate MESSAGE_SENT markers"
            )));
        }
        let Some(sequence) = marker.sequence else {
            return Err(integrity(
                "MESSAGE_SENT marker has no persisted sequence".to_owned(),
            ));
        };
        marker_by_message.insert((*message_id).to_owned(), sequence);
    }

    let mut orphans: Vec<&str> = messages_by_id
        .keys()
        .filter(|id| !marker_by_message.contains_key(**id))
        .copied()
        .collect();
    orphans.sort_unstable();
    if let Some(orphan) = orphans.first() {
        return Err(integrity(format!(
            "Room Message '{orphan}' has no same-Room MESSAGE_SENT marker"
        )));
    }
    if marker_by_message.len() != messages_by_id.len() {
        return Err(integrity(
            "Room MESSAGE_SENT marker mapping is not one-to-one".to_owned(),
        ));
    }

    let records = RoomRecords::load(conn, room_id)?;
    let mut record_entries = record_entries(&records, &events)?;

    let mut entries = Vec::with_capacity(events.len());
    for event in &events {
        let Some(sequence) = event.sequence else {
            return Err(integrity("Room event has no persisted sequence".to_owned()));
        };
        if event.kind == EventType::MessageSent {
            let id = refs(event, "message:")[0];
            entries.push(from_message(messages_by_id[id], sequence));
        } else if let Some(entry) = record_entries.remove(&sequence) {
            entries.push(entry);
        } else {
            entries.push(from_event(event, sequence));
        }
    }
    entries.sort_by_key(|e| e.sequence);
    Ok(entries)
}
