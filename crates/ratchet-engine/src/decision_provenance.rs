//! Read-only decision provenance (reference
//! `ratchet/core/decision_provenance.py`, SPEC §27 P8): one canonical
//! decision projected from ledger records only — its promotion exchange,
//! authoring runs, delivery binding, citations and supersession — with every
//! link the ledger does not hold reported as a gap. Prose is never
//! classified and nothing is written.

use ratchet_domain::json::Json;
use ratchet_domain::records::{
    Decision, DecisionStatus, EventLogEntry, EventType, Message, RunStatus,
};
use ratchet_domain::vocab::MessageType;
use ratchet_store::{StoreError, rooms, rows};
use rusqlite::Connection;

use crate::decision_references::{ReferenceError, validate_decision_references};

pub const PROVENANCE_VERSION: &str = "ratchet.decision.provenance.v1";

/// The graph's node classes, in output order.
const GRAPH_CLASSES: [&str; 5] = ["proposal", "objection", "evidence", "rebuttal", "decision"];

/// Canonical decision records contradict their supposed provenance
/// (reference `DecisionProvenanceError`).
#[derive(Debug, thiserror::Error)]
pub enum ProvenanceError {
    #[error("{0}")]
    Contradiction(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<ReferenceError> for ProvenanceError {
    fn from(err: ReferenceError) -> Self {
        match err {
            ReferenceError::Invalid(message) => ProvenanceError::Contradiction(message),
            ReferenceError::Store(err) => ProvenanceError::Store(err),
        }
    }
}

fn refuse<T>(message: &str) -> Result<T, ProvenanceError> {
    Err(ProvenanceError::Contradiction(message.to_owned()))
}

/// Python `text[:limit]`: the first `limit` characters.
fn head(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// Python `a or b`: `b` when `a` is missing or empty.
fn or<'a>(value: Option<&'a str>, fallback: &'a str) -> &'a str {
    value.filter(|v| !v.is_empty()).unwrap_or(fallback)
}

fn strings(values: &[String]) -> Json {
    Json::Array(values.iter().map(Json::str).collect())
}

/// A cited record the shared validator already resolved; its absence means
/// the ledger changed underneath the read.
fn cited<T>(record: Option<T>, reference: &str) -> Result<T, ProvenanceError> {
    record.ok_or_else(|| {
        ProvenanceError::Contradiction(format!("cited record '{reference}' disappeared"))
    })
}

/// One explicit citation as the reader sees it (reference `_citation_node`).
fn citation_node(conn: &Connection, reference: &str) -> Result<Json, ProvenanceError> {
    let (kind, record_id) = reference.split_once(':').unwrap_or((reference, ""));
    let (kind, by, summary) = match kind {
        "message" => {
            let item = cited(rows::load_message(conn, record_id)?, reference)?;
            (
                item.kind.as_str().to_owned(),
                item.sender,
                head(&item.content, 500),
            )
        }
        "finding" => {
            let item = cited(rooms::load_finding(conn, record_id)?, reference)?;
            let summary = head(&format!("{}: {}", item.title, item.description), 500);
            ("finding".to_owned(), item.review_run_id, summary)
        }
        "plan" | "artifact" => {
            let item = cited(rows::load_artifact(conn, record_id)?, reference)?;
            let content = or(item.content.as_deref(), or(item.content_ref.as_deref(), ""));
            (
                item.kind.as_str().to_owned(),
                or(item.run_id.as_deref(), "ratchet").to_owned(),
                head(content, 500),
            )
        }
        "evidence" => {
            let item = cited(rows::load_evidence(conn, record_id)?, reference)?;
            (
                item.kind.as_str().to_owned(),
                item.produced_by,
                format!("task:{}", item.task_id),
            )
        }
        _ => {
            let item = cited(rows::load_decision(conn, record_id)?, reference)?;
            let by = or(
                item.accepted_by.as_deref(),
                or(item.proposed_by.as_deref(), "unknown"),
            );
            (
                format!("decision:{}", item.status.as_str()),
                by.to_owned(),
                head(&item.statement, 500),
            )
        }
    };
    Ok(Json::object(vec![
        ("reference", Json::str(reference)),
        ("kind", Json::str(kind)),
        ("by", Json::str(by)),
        ("summary", Json::str(summary)),
    ]))
}

fn single<'a>(
    entries: &[&'a EventLogEntry],
    label: &str,
) -> Result<Option<&'a EventLogEntry>, ProvenanceError> {
    match entries {
        [] => Ok(None),
        [entry] => Ok(Some(entry)),
        _ => refuse(&format!("multiple {label} events")),
    }
}

struct Node {
    reference: String,
    summary: String,
    source: &'static str,
}

/// The typed decision graph (reference `_decision_graph`): only verified
/// records are classified, never prose content.
fn decision_graph(
    conn: &Connection,
    decision: &Decision,
    parent: Option<&Message>,
    gaps: &[String],
) -> Result<Json, ProvenanceError> {
    let mut nodes: Vec<(&str, Vec<Node>)> =
        GRAPH_CLASSES.iter().map(|k| (*k, Vec::new())).collect();
    let mut add = |kind: &str, reference: String, summary: &str, source: &'static str| {
        let Some((_, class)) = nodes.iter_mut().find(|(k, _)| *k == kind) else {
            return;
        };
        if class.iter().any(|node| node.reference == reference) {
            return;
        }
        class.push(Node {
            reference,
            summary: head(summary, 500),
            source,
        });
    };

    if let Some(parent) = parent {
        let kind = if parent.kind == MessageType::Proposal {
            "proposal"
        } else {
            "objection"
        };
        add(
            kind,
            format!("message:{}", parent.id),
            &parent.content,
            "promotion_exchange",
        );
    }
    for reference in &decision.references {
        let (kind, record_id) = reference.split_once(':').unwrap_or((reference, ""));
        match kind {
            "message" => {
                let message = cited(rows::load_message(conn, record_id)?, reference)?;
                let class = match message.kind {
                    MessageType::Proposal => Some("proposal"),
                    MessageType::Challenge => Some("objection"),
                    MessageType::Rebuttal => Some("rebuttal"),
                    _ => None,
                };
                if let Some(class) = class {
                    add(
                        class,
                        reference.clone(),
                        &message.content,
                        "explicit_citation",
                    );
                }
            }
            "finding" | "evidence" => {
                let node = citation_node(conn, reference)?;
                let summary = node
                    .get("summary")
                    .and_then(Json::as_str)
                    .unwrap_or_default();
                add("evidence", reference.clone(), summary, "explicit_citation");
            }
            "decision" => {
                let cited_decision = cited(rows::load_decision(conn, record_id)?, reference)?;
                add(
                    "decision",
                    reference.clone(),
                    &cited_decision.statement,
                    "explicit_citation",
                );
            }
            _ => {}
        }
    }
    let decision_ref = format!("decision:{}", decision.id);
    add(
        "decision",
        decision_ref.clone(),
        &decision.statement,
        "canonical_decision",
    );

    for (_, class) in &mut nodes {
        class.sort_by(|a, b| a.reference.cmp(&b.reference));
    }
    let mut edges: Vec<(&str, &str)> = nodes
        .iter()
        .flat_map(|(_, class)| class.iter())
        .filter(|node| node.reference != decision_ref)
        .map(|node| (node.reference.as_str(), node.source))
        .collect();
    edges.sort();
    let mut graph_gaps: Vec<String> = gaps.to_vec();
    graph_gaps.extend(
        nodes
            .iter()
            .filter(|(_, class)| class.is_empty())
            .map(|(kind, _)| format!("unrecorded_{kind}")),
    );

    let node_json = |node: &Node| {
        Json::object(vec![
            ("provenance_ref", Json::str(&node.reference)),
            ("summary", Json::str(&node.summary)),
            ("source", Json::str(node.source)),
        ])
    };
    Ok(Json::object(vec![
        (
            "nodes",
            Json::Object(
                nodes
                    .iter()
                    .map(|(kind, class)| {
                        (
                            (*kind).to_owned(),
                            Json::Array(class.iter().map(node_json).collect()),
                        )
                    })
                    .collect(),
            ),
        ),
        (
            "edges",
            Json::Array(
                edges
                    .iter()
                    .map(|(from, relation)| {
                        Json::object(vec![
                            ("from", Json::str(*from)),
                            ("to", Json::str(&decision_ref)),
                            ("relation", Json::str(*relation)),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("gaps", strings(&graph_gaps)),
    ]))
}

fn same_scope(room_id: Option<&str>, task_id: Option<&str>, decision: &Decision) -> bool {
    room_id == decision.room_id.as_deref() && task_id == decision.task_id.as_deref()
}

/// Project one decision without writes, agent calls or transcript
/// inference (reference `build_decision_provenance`); the
/// `ratchet.decision.provenance.v1` document in the reference's key order.
pub fn build_decision_provenance(
    conn: &Connection,
    decision: &Decision,
) -> Result<Json, ProvenanceError> {
    validate_decision_references(conn, decision)?;
    let token = format!("decision:{}", decision.id);
    let all_events = rows::all_events(conn)?;
    let events: Vec<&EventLogEntry> = all_events
        .iter()
        .filter(|e| e.references.contains(&token))
        .collect();
    let of = |kinds: &[EventType]| -> Vec<&EventLogEntry> {
        events
            .iter()
            .copied()
            .filter(|e| kinds.contains(&e.kind))
            .collect()
    };
    let proposed = single(&of(&[EventType::DecisionProposed]), "proposal")?;
    let outcome = single(
        &of(&[EventType::DecisionAccepted, EventType::DecisionRejected]),
        "outcome",
    )?;
    let mut gaps: Vec<String> = Vec::new();
    if proposed.is_none() {
        gaps.push("proposal_event".to_owned());
    }
    match outcome {
        None => gaps.push("outcome_event".to_owned()),
        Some(event)
            if (event.kind == EventType::DecisionRejected
                && decision.status != DecisionStatus::Rejected)
                || (event.kind == EventType::DecisionAccepted
                    && !matches!(
                        decision.status,
                        DecisionStatus::Accepted | DecisionStatus::Superseded
                    )) =>
        {
            return refuse("decision status contradicts outcome event");
        }
        Some(_) => {}
    }
    for event in [proposed, outcome].into_iter().flatten() {
        if !same_scope(event.room_id.as_deref(), event.task_id.as_deref(), decision) {
            return refuse("decision event has foreign scope");
        }
    }

    let mut reply_id = decision.source_reply_id.clone();
    if reply_id.is_none()
        && let Some(proposed) = proposed
    {
        let message_ids: Vec<&str> = proposed
            .references
            .iter()
            .filter_map(|r| r.strip_prefix("message:"))
            .collect();
        let mut replies = Vec::new();
        for id in &message_ids {
            if let Some(candidate) = rows::load_message(conn, id)?
                && candidate
                    .reply_to_id
                    .as_deref()
                    .is_some_and(|parent| message_ids.contains(&parent))
            {
                replies.push(candidate);
            }
        }
        match replies.as_slice() {
            [reply] => reply_id = Some(reply.id.clone()),
            [] => {}
            _ => return refuse("legacy promotion has ambiguous replies"),
        }
    }
    let reply = match reply_id.as_deref() {
        Some(id) => match rows::load_message(conn, id)? {
            Some(reply) => Some(reply),
            None => return refuse("promotion reply is missing"),
        },
        None => None,
    };
    if reply.is_none() {
        gaps.push("source_reply".to_owned());
    }
    let parent = match reply
        .as_ref()
        .and_then(|r| r.reply_to_id.as_deref())
        .filter(|id| !id.is_empty())
    {
        Some(id) => rows::load_message(conn, id)?,
        None => None,
    };
    if let Some(reply) = &reply {
        let Some(parent) = parent.as_ref().filter(|p| p.id != reply.id) else {
            return refuse("promotion reply has no valid parent");
        };
        if !same_scope(reply.room_id.as_deref(), reply.task_id.as_deref(), decision) {
            return refuse("promotion reply has foreign scope");
        }
        if !same_scope(
            parent.room_id.as_deref(),
            parent.task_id.as_deref(),
            decision,
        ) {
            return refuse("proposal has foreign scope");
        }
        if !matches!(parent.kind, MessageType::Proposal | MessageType::Challenge)
            || reply.kind != MessageType::FinalPosition
        {
            return refuse("promotion exchange has invalid message types");
        }
        let (parent_ref, reply_ref) = (
            format!("message:{}", parent.id),
            format!("message:{}", reply.id),
        );
        for event in [proposed, outcome].into_iter().flatten() {
            if !event.references.contains(&parent_ref) || !event.references.contains(&reply_ref) {
                return refuse("promotion event contradicts exchange");
            }
        }
    }

    let mut runs: Vec<(String, Json)> = Vec::new();
    for (name, message) in [("proposal", parent.as_ref()), ("reply", reply.as_ref())] {
        let Some((message, run_id)) = message.and_then(|m| m.run_id.as_deref().map(|r| (m, r)))
        else {
            runs.push((name.to_owned(), Json::Null));
            if let Some(message) = message
                && !message.sender.starts_with("human:")
                && !message.sender.starts_with("ratchet:")
            {
                gaps.push(format!("{name}_run"));
            }
            continue;
        };
        let run = rows::load_run(conn, run_id)?
            .filter(|run| run.agent == message.sender && run.status == RunStatus::Succeeded);
        let Some(run) = run else {
            return refuse(&format!("{name} authoring run is missing or foreign"));
        };
        runs.push((
            name.to_owned(),
            Json::object(vec![
                ("id", Json::str(&run.id)),
                ("agent", Json::str(&run.agent)),
                ("backend", Json::opt_str(run.backend.as_deref())),
                (
                    "adapter_version",
                    Json::opt_str(run.adapter_version.as_deref()),
                ),
            ]),
        ));
    }

    let mut delivery_marker = None;
    if let (Some(parent), Some(reply)) = (&parent, &reply)
        && let Some(reply_run) = &reply.run_id
    {
        let (parent_ref, run_ref) = (format!("message:{}", parent.id), format!("run:{reply_run}"));
        let bindings: Vec<&EventLogEntry> = all_events
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    EventType::MessageDelivered | EventType::MessageDeliveryFallback
                ) && e.sender.as_deref() == Some("ratchet:delivery")
                    && e.room_id == parent.room_id
                    && e.references.contains(&parent_ref)
                    && e.references.contains(&run_ref)
            })
            .collect();
        match bindings.as_slice() {
            [] => gaps.push("delivery_binding".to_owned()),
            [marker] => delivery_marker = Some(*marker),
            _ => return refuse("multiple delivery bindings for promotion reply"),
        }
    }

    let successors = rows::decisions_superseding(conn, &decision.id)?;
    let successor = match successors.as_slice() {
        [] => None,
        [successor] => Some(successor),
        _ => return refuse("decision has multiple supersession successors"),
    };
    if let Some(successor) = successor
        && (successor.room_id != decision.room_id || successor.task_id != decision.task_id)
    {
        return refuse("supersession successor has foreign scope");
    }
    if decision.status == DecisionStatus::Superseded && successor.is_none() {
        return refuse("superseded decision has no successor");
    }
    if successor.is_some() && decision.status != DecisionStatus::Superseded {
        return refuse("supersession successor contradicts status");
    }
    if let Some(successor) = successor
        && decision.room_id.is_some()
    {
        let (successor_ref, predecessor_ref) = (
            format!("decision:{}", successor.id),
            format!("supersedes_decision:{}", decision.id),
        );
        let markers: Vec<&EventLogEntry> = all_events
            .iter()
            .filter(|e| {
                e.kind == EventType::DecisionSuperseded
                    && e.references.contains(&successor_ref)
                    && e.references.contains(&predecessor_ref)
            })
            .collect();
        if !matches!(markers.as_slice(), [marker] if marker.room_id == decision.room_id) {
            return refuse("Room supersession marker is missing or foreign");
        }
    }
    if let Some(predecessor_id) = &decision.supersedes_decision_id {
        let predecessor = rows::load_decision(conn, predecessor_id)?;
        if !predecessor
            .is_some_and(|p| p.room_id == decision.room_id && p.task_id == decision.task_id)
        {
            return refuse("supersession predecessor is missing or foreign");
        }
    }

    let graph = decision_graph(conn, decision, parent.as_ref(), &gaps)?;
    let citations = &decision.references;
    let mut citation_nodes = Vec::new();
    for reference in citations {
        citation_nodes.push(citation_node(conn, reference)?);
    }
    let mut support = Vec::new();
    let mut objections = Vec::new();
    let mut alternatives = Vec::new();
    for reference in citations {
        if let Some(id) = reference.strip_prefix("message:")
            && let Some(message) = rows::load_message(conn, id)?
        {
            match message.kind {
                MessageType::Opinion | MessageType::Rebuttal => support.push(reference.clone()),
                MessageType::Challenge => objections.push(reference.clone()),
                _ => {}
            }
        } else if let Some(id) = reference.strip_prefix("decision:")
            && rows::load_decision(conn, id)?.is_some_and(|d| d.status == DecisionStatus::Rejected)
        {
            alternatives.push(reference.clone());
        }
    }
    let evidence: Vec<String> = citations
        .iter()
        .filter(|r| r.starts_with("evidence:"))
        .cloned()
        .collect();

    let sequence = |event: Option<&EventLogEntry>| match event.and_then(|e| e.sequence) {
        Some(sequence) => Json::int(sequence),
        None => Json::Null,
    };
    Ok(Json::object(vec![
        ("version", Json::str(PROVENANCE_VERSION)),
        (
            "decision",
            Json::object(vec![
                ("id", Json::str(&decision.id)),
                ("statement", Json::str(&decision.statement)),
                ("rationale", Json::opt_str(decision.rationale.as_deref())),
                ("status", Json::str(decision.status.as_str())),
                ("room_id", Json::opt_str(decision.room_id.as_deref())),
                ("task_id", Json::opt_str(decision.task_id.as_deref())),
                (
                    "proposed_by",
                    Json::opt_str(decision.proposed_by.as_deref()),
                ),
                (
                    "accepted_by",
                    Json::opt_str(decision.accepted_by.as_deref()),
                ),
            ]),
        ),
        (
            "exchange",
            Json::object(vec![
                (
                    "proposal_message_id",
                    Json::opt_str(parent.as_ref().map(|p| p.id.as_str())),
                ),
                (
                    "reply_message_id",
                    Json::opt_str(reply.as_ref().map(|r| r.id.as_str())),
                ),
                (
                    "proposal_type",
                    Json::opt_str(parent.as_ref().map(|p| p.kind.as_str())),
                ),
                (
                    "proposal_text",
                    parent
                        .as_ref()
                        .map_or(Json::Null, |p| Json::str(head(&p.content, 1000))),
                ),
                (
                    "reply_text",
                    reply
                        .as_ref()
                        .map_or(Json::Null, |r| Json::str(head(&r.content, 1000))),
                ),
                ("runs", Json::Object(runs)),
            ]),
        ),
        (
            "events",
            Json::object(vec![
                ("proposed", sequence(proposed)),
                ("outcome", sequence(outcome)),
                ("delivery_binding", sequence(delivery_marker)),
                (
                    "delivery_binding_type",
                    Json::opt_str(delivery_marker.map(|e| e.kind.as_str())),
                ),
            ]),
        ),
        ("references", strings(citations)),
        ("graph", graph),
        (
            "canonical_fields",
            Json::object(vec![
                ("source", Json::str("decision_row")),
                ("supported_by", strings(&decision.supported_by)),
                ("challenged_by", strings(&decision.challenged_by)),
                (
                    "verified_by",
                    Json::opt_str(decision.verified_by.as_deref()),
                ),
                (
                    "alternatives_considered",
                    strings(&decision.alternatives_considered),
                ),
                (
                    "primary_objection",
                    Json::opt_str(decision.primary_objection.as_deref()),
                ),
            ]),
        ),
        ("citation_nodes", Json::Array(citation_nodes)),
        ("evidence", strings(&evidence)),
        ("support", strings(&support)),
        ("objections", strings(&objections)),
        ("alternatives", strings(&alternatives)),
        (
            "supersession",
            Json::object(vec![
                (
                    "predecessor_id",
                    Json::opt_str(decision.supersedes_decision_id.as_deref()),
                ),
                (
                    "successor_id",
                    Json::opt_str(successor.map(|s| s.id.as_str())),
                ),
            ]),
        ),
        ("gaps", strings(&gaps)),
    ]))
}
