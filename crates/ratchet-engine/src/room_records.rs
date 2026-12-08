//! Canonical Room records (reference `ratchet/core/room_records.py`, P7.3;
//! App. D.3/D.4): promotion of a consequential Room exchange into a
//! canonical `Decision` — Ratchet's explicit act, never a message side
//! effect.

use ratchet_domain::json::Json;
use ratchet_domain::pytext;
use ratchet_domain::records::{
    Decision, DecisionStatus, EventLogEntry, EventType, Finding, Message, Room,
};
use ratchet_domain::signal::parse_room_decision;
use ratchet_store::records::insert_event;
use ratchet_store::{Store, StoreError, rows};
use rusqlite::Connection;

use crate::decision_references::{ReferenceError, validate_decision_references};

/// Producer of Ratchet-owned canonical Room record writes (App. A.1).
pub const ROOM_RECORDS_SENDER: &str = "ratchet:rooms";

/// A longer supersession chain is corruption, not depth.
const MAX_SUPERSESSION_DEPTH: usize = 64;

/// The strict reply contract advertised only on `ratchet room decide`; it
/// rides outside the frozen D15 envelope.
pub const ROOM_DECISION_CONTRACT: &str = "\n\n---\n\
[ratchet:room-decision] This exchange is a CONSEQUENTIAL Room decision.\n\
Answer with EXACTLY one JSON object and nothing else:\n\
{\"schema_version\":\"ratchet.room_decision.v1\",\"outcome\":\"accept|reject\",\
\"statement\":\"...\",\"rationale\":null,\"references\":[],\"supersedes_decision_id\":null}\n\
references (maximum 16) may cite canonical records of this Room \
(message:<id>, finding:<id>, plan:<id>, artifact:<id>, evidence:<id>, \
decision:<id>). Only an accept outcome may carry \
supersedes_decision_id, and only a currently ACCEPTED decision may be \
superseded. Ratchet promotes the object into canonical Room state; ordinary \
prose promotes nothing.\n";

/// The ACCEPTED, un-superseded, cycle-free predecessor, or `None`.
fn supersession_predecessor(
    conn: &Connection,
    room: &Room,
    decision_id: &str,
) -> Result<Option<Decision>, StoreError> {
    let Some(predecessor) = rows::load_decision(conn, decision_id)? else {
        return Ok(None);
    };
    if predecessor.room_id.as_deref() != Some(room.id.as_str())
        || predecessor.status != DecisionStatus::Accepted
        || !rows::decisions_superseding(conn, &predecessor.id)?.is_empty()
    {
        return Ok(None);
    }
    let mut seen = vec![predecessor.id.clone()];
    let mut cursor = predecessor.clone();
    for _ in 0..MAX_SUPERSESSION_DEPTH {
        let Some(ancestor_id) = cursor.supersedes_decision_id.clone() else {
            return Ok(Some(predecessor));
        };
        let Some(ancestor) = rows::load_decision(conn, &ancestor_id)? else {
            return Ok(None);
        };
        if ancestor.room_id.as_deref() != Some(room.id.as_str()) || seen.contains(&ancestor.id) {
            return Ok(None);
        }
        seen.push(ancestor.id.clone());
        cursor = ancestor;
    }
    Ok(None)
}

fn room_event(
    room: &Room,
    kind: EventType,
    sender: &str,
    recipient: Option<&str>,
    content: String,
    references: Vec<String>,
) -> EventLogEntry {
    let mut entry = EventLogEntry::new(kind, content, references);
    entry.room_id = Some(room.id.clone());
    entry.sender = Some(sender.to_owned());
    entry.recipient = recipient.map(str::to_owned);
    entry
}

/// Promote a strict decision reply into canonical Room state. Returns the
/// promoted decision (or the one already promoted from this reply), or
/// `None` when the reply carries no valid decision.
pub fn promote_room_decision(
    store: &mut Store,
    room: &Room,
    parent: &Message,
    reply: &Message,
) -> Result<Option<Decision>, StoreError> {
    if let Some(existing) = rows::decision_for_reply(store.conn(), &reply.id)? {
        return Ok(Some(existing));
    }
    let Some(payload) = parse_room_decision(&reply.content) else {
        return Ok(None);
    };
    let proposed = Decision {
        room_id: Some(room.id.clone()),
        references: payload.references.clone(),
        ..Decision::new(&payload.statement, DecisionStatus::Proposed)
    };
    match validate_decision_references(store.conn(), &proposed) {
        Ok(()) => {}
        Err(ReferenceError::Invalid(_)) => return Ok(None),
        Err(ReferenceError::Store(err)) => return Err(err),
    }
    let mut predecessor = None;
    if let Some(target) = &payload.supersedes_decision_id {
        predecessor = supersession_predecessor(store.conn(), room, target)?;
        if predecessor.is_none() {
            return Ok(None);
        }
    }

    let accepted = payload.accept;
    store.transaction(|conn| {
        if let Some(existing) = rows::decision_for_reply(conn, &reply.id)? {
            return Ok(Some(existing));
        }
        let decision = Decision {
            rationale: payload.rationale.clone(),
            proposed_by: Some(parent.sender.clone()),
            accepted_by: accepted.then(|| reply.sender.clone()),
            room_id: Some(room.id.clone()),
            references: payload.references.clone(),
            source_reply_id: Some(reply.id.clone()),
            supersedes_decision_id: if accepted {
                payload.supersedes_decision_id.clone()
            } else {
                None
            },
            ..Decision::new(
                &payload.statement,
                if accepted {
                    DecisionStatus::Accepted
                } else {
                    DecisionStatus::Rejected
                },
            )
        };
        rows::insert_decision(conn, &decision)?;
        let exchange_refs = vec![
            format!("room:{}", room.id),
            format!("decision:{}", decision.id),
            format!("message:{}", parent.id),
            format!("message:{}", reply.id),
        ];
        insert_event(
            conn,
            &room_event(
                room,
                EventType::DecisionProposed,
                &parent.sender,
                Some(&reply.sender),
                format!(
                    "decision proposed via Room exchange: {}",
                    pytext::prefix(&payload.statement, 120)
                ),
                exchange_refs.clone(),
            ),
        )?;
        insert_event(
            conn,
            &room_event(
                room,
                if accepted {
                    EventType::DecisionAccepted
                } else {
                    EventType::DecisionRejected
                },
                &reply.sender,
                Some(&parent.sender),
                format!(
                    "decision {} by agent '{}'",
                    if accepted { "accepted" } else { "rejected" },
                    reply.sender
                ),
                exchange_refs,
            ),
        )?;
        if accepted && let Some(predecessor) = &predecessor {
            rows::update_decision_status(conn, &predecessor.id, DecisionStatus::Superseded)?;
            insert_event(
                conn,
                &room_event(
                    room,
                    EventType::DecisionSuperseded,
                    ROOM_RECORDS_SENDER,
                    None,
                    format!("decision {} superseded by {}", predecessor.id, decision.id),
                    vec![
                        format!("room:{}", room.id),
                        format!("decision:{}", decision.id),
                        format!("supersedes_decision:{}", predecessor.id),
                    ],
                ),
            )?;
        }
        Ok(Some(decision))
    })
}

/// Canonical Room findings for one review record of a Room-bound task
/// (reference `build_review_findings`): unsaved rows plus their
/// FINDING_RECORDED markers, persisted by the caller with the review
/// artifacts. A standalone task mints nothing.
pub fn build_review_findings(
    task: &ratchet_domain::records::Task,
    review_artifact: &ratchet_domain::records::Artifact,
    review_run: &ratchet_domain::records::Run,
    report: &ratchet_domain::review::ReviewReport,
) -> (Vec<Finding>, Vec<EventLogEntry>) {
    let Some(room_id) = task.room_id.as_deref() else {
        return (Vec::new(), Vec::new());
    };
    let mut findings = Vec::new();
    let mut events = Vec::new();
    for item in &report.findings {
        let location = item.location.as_ref().map(|l| {
            let line = |v: Option<i64>| v.map_or(Json::Null, |n| Json::Int(n.to_string()));
            Json::object(vec![
                ("path", Json::str(&l.path)),
                ("start_line", line(l.start_line)),
                ("end_line", line(l.end_line)),
            ])
            .python()
        });
        let finding = Finding {
            id: ratchet_domain::new_id(),
            room_id: room_id.to_owned(),
            task_id: task.id.clone(),
            review_artifact_id: review_artifact.id.clone(),
            review_run_id: review_run.id.clone(),
            source_finding_id: item.id.clone(),
            severity: item.severity.clone(),
            title: item.title.clone(),
            description: item.description.clone(),
            requested_change: item.requested_change.clone(),
            validation_expectation: item.validation_expectation.clone(),
            location_json: location,
            created_at: ratchet_domain::Timestamp::now().to_string(),
        };
        let mut entry = EventLogEntry::new(
            EventType::FindingRecorded,
            format!("{} finding: {}", item.severity, item.title),
            vec![
                format!("room:{room_id}"),
                format!("task:{}", task.id),
                format!("finding:{}", finding.id),
                format!("artifact:{}", review_artifact.id),
            ],
        );
        entry.room_id = Some(room_id.to_owned());
        entry.task_id = Some(task.id.clone());
        entry.sender = Some(ROOM_RECORDS_SENDER.to_owned());
        events.push(entry);
        findings.push(finding);
    }
    (findings, events)
}
