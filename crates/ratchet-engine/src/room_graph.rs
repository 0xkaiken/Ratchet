//! The canonical Room graph read model (reference `ratchet/core/room_graph.py`,
//! P7.3; App. D.3): one plan chain per Room-bound task (human freezes and
//! P6.4 revisions), Room decisions with their promotion source and
//! supersession edges, and Room findings with their review records — all
//! re-derived fail-closed from raw canonical records.

use std::collections::{HashMap, HashSet};

use ratchet_domain::build_records::RoomPlanFreeze;
use ratchet_domain::records::{
    Artifact, ArtifactKind, Decision, DecisionStatus, EventLogEntry, EventType, Finding, Message,
    Room, Run, RunStatus,
};
use ratchet_domain::signal::PlanRevision;
use ratchet_domain::vocab::{AgentRole, EvidenceKind, MessageType};
use ratchet_store::{StoreError, rooms, rows};
use rusqlite::Connection;

use crate::decision_references::{
    ReferenceError, resolve_finding_source, validate_decision_references,
};
use crate::delivery::DELIVERY_SENDER;
use crate::room_feed::first_line;

const MAX_CHAIN: usize = 64;

/// Persisted Room canonical records contradict each other.
#[derive(Debug, thiserror::Error)]
pub enum GraphError {
    #[error("{0}")]
    Integrity(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

fn fail<T>(detail: String) -> Result<T, GraphError> {
    Err(GraphError::Integrity(detail))
}

/// `frozen` (human freeze) or `revised` (P6.4 plan-changing decision).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanEdge {
    Frozen,
    Revised,
}

impl PlanEdge {
    pub fn as_str(self) -> &'static str {
        match self {
            PlanEdge::Frozen => "frozen",
            PlanEdge::Revised => "revised",
        }
    }
}

/// One canonical plan in a Room-bound task's chain.
#[derive(Debug, Clone)]
pub struct RoomPlanNode {
    pub plan: Artifact,
    pub edge: PlanEdge,
    pub supersedes_plan_artifact_id: Option<String>,
    pub freeze_record_id: Option<String>,
    pub frozen_by: Option<String>,
    pub source_message_id: Option<String>,
    pub source_run_id: Option<String>,
    pub decision_id: Option<String>,
    pub signal_message_id: Option<String>,
    pub reply_message_id: Option<String>,
}

impl RoomPlanNode {
    pub fn first_line(&self) -> String {
        first_line(self.plan.content.as_deref().unwrap_or_default())
    }
}

/// The canonical plan chain of one Room-bound task (root → tip).
#[derive(Debug, Clone)]
pub struct RoomPlanChain {
    pub task_id: String,
    pub nodes: Vec<RoomPlanNode>,
}

impl RoomPlanChain {
    pub fn tip(&self) -> Option<&Artifact> {
        self.nodes.last().map(|n| &n.plan)
    }
}

fn report_records(
    conn: &Connection,
    room_id: &str,
    task_id: &str,
    schema: &str,
) -> Result<Vec<Artifact>, StoreError> {
    Ok(rows::artifacts_for_room_task(conn, room_id, task_id)?
        .into_iter()
        .filter(|a| {
            a.kind == ArtifactKind::Report
                && a.content.as_deref().unwrap_or_default().contains(schema)
        })
        .collect())
}

fn plan_produced(
    conn: &Connection,
    task_id: &str,
    run_id: &str,
    artifact_id: &str,
) -> Result<bool, StoreError> {
    Ok(rows::evidence_for_task(conn, task_id, None)?
        .iter()
        .any(|r| {
            r.kind == EvidenceKind::PlanProduced
                && r.run_id.as_deref() == Some(run_id)
                && r.artifact_id.as_deref() == Some(artifact_id)
        }))
}

fn markers(
    conn: &Connection,
    room_id: &str,
    kind: EventType,
) -> Result<Vec<EventLogEntry>, StoreError> {
    Ok(rows::events_of_type(conn, kind)?
        .into_iter()
        .filter(|e| e.room_id.as_deref() == Some(room_id))
        .collect())
}

/// Exactly one `kind` marker of this Room naming `record_ref`.
pub(crate) fn single_marker(
    conn: &Connection,
    room_id: &str,
    kind: EventType,
    record_ref: &str,
    detail: &str,
) -> Result<EventLogEntry, GraphError> {
    let mut matches: Vec<EventLogEntry> = markers(conn, room_id, kind)?
        .into_iter()
        .filter(|m| m.references.iter().any(|r| r == record_ref))
        .collect();
    if matches.len() != 1 {
        return fail(format!(
            "{detail} has {} {} markers (expected exactly one)",
            matches.len(),
            kind.as_str()
        ));
    }
    Ok(matches.remove(0))
}

/// Re-derive a human freeze's source chain from persisted records.
fn require_human_freeze_source(
    conn: &Connection,
    room_id: &str,
    freeze: &RoomPlanFreeze,
) -> Result<(), GraphError> {
    let reply = rows::load_message(conn, &freeze.source_message_id)?
        .filter(|r| r.room_id.as_deref() == Some(room_id));
    let Some(reply) = reply else {
        return fail(format!(
            "freeze record '{}' source reply is missing or foreign",
            freeze.source_message_id
        ));
    };
    let Some(parent_id) = reply
        .reply_to_id
        .as_deref()
        .filter(|_| reply.run_id.as_deref() == Some(freeze.source_run_id.as_str()))
    else {
        return fail(format!(
            "freeze source reply '{}' contradicts its freeze record",
            reply.id
        ));
    };
    let parent = rows::load_message(conn, parent_id)?;
    let canonical = parent.as_ref().is_some_and(|parent| {
        parent.room_id.as_deref() == Some(room_id)
            && parent.task_id.is_none()
            && parent.recipient_role.as_deref() == Some(AgentRole::Planner.as_str())
            && parent.recipient.as_deref() == Some(reply.sender.as_str())
            && parent.kind == MessageType::ClarificationRequest
            && reply.kind == MessageType::ClarificationResponse
            && !reply.blocking
    });
    let Some(parent) = parent.filter(|_| canonical) else {
        return fail(format!(
            "freeze source reply '{}' is not a canonical planner discussion answer",
            reply.id
        ));
    };
    let run_ok = rows::load_run(conn, &freeze.source_run_id)?.is_some_and(|run| {
        run.agent == reply.sender
            && run.role == AgentRole::Planner
            && run.status == RunStatus::Succeeded
    });
    if !run_ok {
        return fail(format!(
            "freeze source run '{}' is not a successful planner run",
            freeze.source_run_id
        ));
    }
    let parent_ref = format!("message:{}", parent.id);
    let run_ref = format!("run:{}", freeze.source_run_id);
    let bound = markers(conn, room_id, EventType::MessageDelivered)?
        .iter()
        .any(|m| {
            m.references.contains(&parent_ref)
                && m.references.contains(&run_ref)
                && m.sender.as_deref() == Some(DELIVERY_SENDER)
        });
    if !bound {
        return fail(format!(
            "freeze source parent '{}' is not delivery-bound to its run",
            parent.id
        ));
    }
    Ok(())
}

/// Re-derive one P6.4 revision edge from persisted records.
fn require_revision_provenance(
    conn: &Connection,
    room_id: &str,
    task_id: &str,
    revision: &PlanRevision,
    successor: &Artifact,
) -> Result<(), GraphError> {
    let decision_ok = rows::load_decision(conn, &revision.decision_id)?.is_some_and(|d| {
        d.room_id.as_deref() == Some(room_id)
            && d.task_id.as_deref() == Some(task_id)
            && d.status == DecisionStatus::Accepted
    });
    if !decision_ok {
        return fail(format!(
            "plan revision '{}' names a decision that is not an accepted Room decision",
            successor.id
        ));
    }
    let signal_ok = rows::load_message(conn, &revision.signal_message_id)?.is_some_and(|m| {
        m.room_id.as_deref() == Some(room_id)
            && m.task_id.as_deref() == Some(task_id)
            && matches!(m.kind, MessageType::Challenge | MessageType::Proposal)
            && m.recipient_role.as_deref() == Some(AgentRole::Planner.as_str())
    });
    if !signal_ok {
        return fail(format!(
            "plan revision '{}' names an invalid signal message",
            successor.id
        ));
    }
    let reply = rows::load_message(conn, &revision.reply_message_id)?.filter(|m| {
        m.room_id.as_deref() == Some(room_id)
            && m.task_id.as_deref() == Some(task_id)
            && m.kind == MessageType::FinalPosition
            && m.reply_to_id.as_deref() == Some(revision.signal_message_id.as_str())
    });
    let Some(reply) = reply else {
        return fail(format!(
            "plan revision '{}' names an invalid reply message",
            successor.id
        ));
    };
    let run_id = reply.run_id.clone().unwrap_or_default();
    if successor.run_id != reply.run_id || !plan_produced(conn, task_id, &run_id, &successor.id)? {
        return fail(format!(
            "plan revision '{}' is not bound to its authoring run's evidence",
            successor.id
        ));
    }
    Ok(())
}

fn chain_nodes(
    conn: &Connection,
    room_id: &str,
    task_id: &str,
) -> Result<Vec<RoomPlanNode>, GraphError> {
    let plans: Vec<Artifact> = rows::artifacts_for_room_task(conn, room_id, task_id)?
        .into_iter()
        .filter(|a| a.kind == ArtifactKind::Plan)
        .collect();
    let mut freezes: Vec<(Artifact, RoomPlanFreeze)> = Vec::new();
    for artifact in report_records(conn, room_id, task_id, "\"ratchet.room.plan_freeze.v1\"")? {
        let Some(freeze) = RoomPlanFreeze::decode(artifact.content.as_deref().unwrap_or_default())
        else {
            return fail(format!("freeze record '{}' is undecodable", artifact.id));
        };
        if freeze.room_id != room_id || freeze.task_id != task_id {
            return fail(format!(
                "freeze record '{}' names a different Room or task",
                artifact.id
            ));
        }
        if !freeze.frozen_by.starts_with("human:") {
            return fail(format!(
                "freeze record '{}' was not frozen by a human",
                artifact.id
            ));
        }
        freezes.push((artifact, freeze));
    }
    let mut revisions: Vec<(Artifact, PlanRevision)> = Vec::new();
    for artifact in report_records(conn, room_id, task_id, "\"ratchet.plan_revision.v1\"")? {
        let Some(revision) = PlanRevision::decode(artifact.content.as_deref().unwrap_or_default())
        else {
            return fail(format!(
                "plan revision record '{}' is undecodable",
                artifact.id
            ));
        };
        if revision.task_id != task_id {
            return fail(format!(
                "plan revision record '{}' names a different task",
                artifact.id
            ));
        }
        revisions.push((artifact, revision));
    }
    if plans.is_empty() {
        if !freezes.is_empty() || !revisions.is_empty() {
            return fail(format!(
                "task '{task_id}' has plan records but no plan artifacts"
            ));
        }
        return Ok(Vec::new());
    }

    let by_id: HashMap<&str, &Artifact> = plans.iter().map(|p| (p.id.as_str(), p)).collect();
    // Insertion-ordered maps, as the reference's dicts.
    let mut freeze_by_plan: Vec<(&str, &Artifact, &RoomPlanFreeze)> = Vec::new();
    for (record, freeze) in &freezes {
        if !by_id.contains_key(freeze.plan_artifact_id.as_str()) {
            return fail(format!(
                "freeze record '{}' names a missing plan artifact",
                record.id
            ));
        }
        if freeze_by_plan
            .iter()
            .any(|(id, _, _)| *id == freeze.plan_artifact_id)
        {
            return fail(format!(
                "plan artifact '{}' has two freeze records",
                freeze.plan_artifact_id
            ));
        }
        freeze_by_plan.push((&freeze.plan_artifact_id, record, freeze));
    }
    let mut revision_by_plan: Vec<(&str, &PlanRevision)> = Vec::new();
    for (record, revision) in &revisions {
        if !by_id.contains_key(revision.plan_artifact_id.as_str())
            || !by_id.contains_key(revision.supersedes_plan_artifact_id.as_str())
        {
            return fail(format!(
                "plan revision record '{}' names a missing plan artifact",
                record.id
            ));
        }
        if revision_by_plan
            .iter()
            .any(|(id, _)| *id == revision.plan_artifact_id)
        {
            return fail(format!(
                "plan artifact '{}' has two revision records",
                revision.plan_artifact_id
            ));
        }
        revision_by_plan.push((&revision.plan_artifact_id, revision));
    }

    let node_for = |plan_id: &str| -> Option<RoomPlanNode> {
        if let Some((_, record, freeze)) = freeze_by_plan.iter().find(|(id, _, _)| *id == plan_id) {
            return Some(RoomPlanNode {
                plan: (*by_id[plan_id]).clone(),
                edge: PlanEdge::Frozen,
                supersedes_plan_artifact_id: freeze.supersedes_plan_artifact_id.clone(),
                freeze_record_id: Some(record.id.clone()),
                frozen_by: Some(freeze.frozen_by.clone()),
                source_message_id: Some(freeze.source_message_id.clone()),
                source_run_id: Some(freeze.source_run_id.clone()),
                decision_id: None,
                signal_message_id: None,
                reply_message_id: None,
            });
        }
        revision_by_plan
            .iter()
            .find(|(id, _)| *id == plan_id)
            .map(|(_, revision)| RoomPlanNode {
                plan: (*by_id[plan_id]).clone(),
                edge: PlanEdge::Revised,
                supersedes_plan_artifact_id: Some(revision.supersedes_plan_artifact_id.clone()),
                freeze_record_id: None,
                frozen_by: None,
                source_message_id: None,
                source_run_id: Some(revision.author_run_id.clone()),
                decision_id: Some(revision.decision_id.clone()),
                signal_message_id: Some(revision.signal_message_id.clone()),
                reply_message_id: Some(revision.reply_message_id.clone()),
            })
    };

    let mut edges: HashMap<String, RoomPlanNode> = HashMap::new();
    let edge_ids = freeze_by_plan
        .iter()
        .map(|(id, _, _)| *id)
        .chain(revision_by_plan.iter().map(|(id, _)| *id));
    for plan_id in edge_ids {
        let node = node_for(plan_id).expect("built from the same mapping");
        let Some(predecessor) = node.supersedes_plan_artifact_id.clone() else {
            continue;
        };
        if !by_id.contains_key(predecessor.as_str()) {
            return fail(format!(
                "plan artifact '{plan_id}' supersedes a missing plan artifact"
            ));
        }
        if edges.contains_key(&predecessor) {
            return fail(format!("plan artifact '{predecessor}' is superseded twice"));
        }
        edges.insert(predecessor, node);
    }

    let roots: Vec<&str> = freeze_by_plan
        .iter()
        .filter(|(_, _, f)| f.supersedes_plan_artifact_id.is_none())
        .map(|(id, _, _)| *id)
        .collect();
    let [root] = roots.as_slice() else {
        return fail(format!(
            "task '{task_id}' has {} frozen plan roots (expected exactly one)",
            roots.len()
        ));
    };
    let mut chain: Vec<RoomPlanNode> = Vec::new();
    let mut current = (*root).to_owned();
    let mut seen: HashSet<String> = HashSet::new();
    for _ in 0..MAX_CHAIN {
        if !seen.insert(current.clone()) {
            return fail(format!(
                "task '{task_id}' plan chain is cyclic at '{current}'"
            ));
        }
        let Some(node) = node_for(&current) else {
            return fail(format!(
                "plan artifact '{current}' is outside the canonical chain"
            ));
        };
        chain.push(node);
        match edges.get(&current) {
            Some(successor) => current = successor.plan.id.clone(),
            None => break,
        }
    }
    let leftover: Vec<&str> = plans
        .iter()
        .filter(|p| !seen.contains(&p.id))
        .map(|p| p.id.as_str())
        .collect();
    if !leftover.is_empty() {
        return fail(format!(
            "task '{task_id}' has plan artifacts outside the chain: {}",
            leftover.join(", ")
        ));
    }

    for node in &chain {
        match node.edge {
            PlanEdge::Frozen => {
                let (_, _, freeze) = freeze_by_plan
                    .iter()
                    .find(|(id, _, _)| *id == node.plan.id)
                    .expect("node construction guarantees it");
                require_human_freeze_source(conn, room_id, freeze)?;
                if node.plan.run_id.as_deref() != Some(freeze.source_run_id.as_str())
                    || !plan_produced(conn, task_id, &freeze.source_run_id, &node.plan.id)?
                {
                    return fail(format!(
                        "frozen plan '{}' is not bound to its authoring run's evidence",
                        node.plan.id
                    ));
                }
                single_marker(
                    conn,
                    room_id,
                    EventType::RoomPlanFrozen,
                    &format!("plan:{}", node.plan.id),
                    &format!("frozen plan '{}'", node.plan.id),
                )?;
            }
            PlanEdge::Revised => {
                let (_, revision) = revision_by_plan
                    .iter()
                    .find(|(id, _)| *id == node.plan.id)
                    .expect("node construction guarantees it");
                require_revision_provenance(conn, room_id, task_id, revision, &node.plan)?;
                let marker = single_marker(
                    conn,
                    room_id,
                    EventType::RoomPlanRevised,
                    &format!("plan:{}", node.plan.id),
                    &format!("revised plan '{}'", node.plan.id),
                )?;
                let expected = format!(
                    "supersedes_plan:{}",
                    node.supersedes_plan_artifact_id
                        .as_deref()
                        .unwrap_or("None")
                );
                if !marker.references.contains(&expected) {
                    return fail(format!(
                        "revised plan '{}' marker contradicts its predecessor",
                        node.plan.id
                    ));
                }
            }
        }
    }
    Ok(chain)
}

/// The canonical plan chain of one Room-bound task (root → tip).
pub fn resolve_room_plan_chain(
    conn: &Connection,
    room_id: &str,
    task_id: &str,
) -> Result<RoomPlanChain, GraphError> {
    Ok(RoomPlanChain {
        task_id: task_id.to_owned(),
        nodes: chain_nodes(conn, room_id, task_id)?,
    })
}

/// One Room-scoped decision with its durable provenance.
#[derive(Debug, Clone)]
pub struct RoomDecisionNode {
    pub decision: Decision,
    pub source_reply: Message,
    pub superseded_by: Option<String>,
}

/// One Room-scoped finding with its source review record.
#[derive(Debug, Clone)]
pub struct RoomFindingNode {
    pub finding: Finding,
    pub review_artifact: Artifact,
    pub review_run: Run,
}

/// The complete canonical graph of one Room.
#[derive(Debug, Clone)]
pub struct RoomGraph {
    pub room: Room,
    pub plans: Vec<RoomPlanChain>,
    pub decisions: Vec<RoomDecisionNode>,
    pub findings: Vec<RoomFindingNode>,
}

fn decision_nodes(conn: &Connection, room_id: &str) -> Result<Vec<RoomDecisionNode>, GraphError> {
    let decisions = rows::decisions_for_room_by_time(conn, room_id)?;
    let by_id: HashMap<&str, &Decision> = decisions.iter().map(|d| (d.id.as_str(), d)).collect();
    // Supersession edges first: a predecessor's node is built before its
    // successor appears in iteration order.
    let mut successors: HashMap<String, String> = HashMap::new();
    for decision in &decisions {
        let Some(target) = decision.supersedes_decision_id.as_deref() else {
            continue;
        };
        let Some(predecessor) = by_id.get(target) else {
            return fail(format!(
                "Room decision '{}' supersedes a foreign decision",
                decision.id
            ));
        };
        if successors.contains_key(&predecessor.id) {
            return fail(format!(
                "Room decision '{}' has two successors",
                predecessor.id
            ));
        }
        successors.insert(predecessor.id.clone(), decision.id.clone());
    }
    let mut nodes = Vec::new();
    for decision in &decisions {
        let Some(source) = decision.source_reply_id.as_deref() else {
            return fail(format!(
                "Room decision '{}' has no promotion source (source_reply_id)",
                decision.id
            ));
        };
        let reply =
            rows::load_message(conn, source)?.filter(|r| r.room_id.as_deref() == Some(room_id));
        let Some(reply) = reply else {
            return fail(format!(
                "Room decision '{}' names a missing or foreign promotion reply",
                decision.id
            ));
        };
        match validate_decision_references(conn, decision) {
            Ok(()) => {}
            Err(ReferenceError::Invalid(text)) => {
                return fail(format!(
                    "Room decision '{}' cites an invalid reference: {text}",
                    decision.id
                ));
            }
            Err(ReferenceError::Store(err)) => return Err(err.into()),
        }
        if decision.status == DecisionStatus::Superseded && !successors.contains_key(&decision.id) {
            return fail(format!(
                "Room decision '{}' is superseded without a successor",
                decision.id
            ));
        }
        if let Some(target) = decision.supersedes_decision_id.as_deref() {
            let predecessor = by_id[target];
            if predecessor.status != DecisionStatus::Superseded {
                return fail(format!(
                    "Room decision '{}' supersedes a decision that is not superseded",
                    decision.id
                ));
            }
            if decision.status != DecisionStatus::Accepted {
                return fail(format!(
                    "Room decision '{}' is not accepted but supersedes another",
                    decision.id
                ));
            }
            let marker = single_marker(
                conn,
                room_id,
                EventType::DecisionSuperseded,
                &format!("decision:{}", decision.id),
                &format!("supersession of '{}'", predecessor.id),
            )?;
            if !marker
                .references
                .contains(&format!("supersedes_decision:{}", predecessor.id))
            {
                return fail(format!(
                    "supersession marker for '{}' contradicts the canonical edge",
                    predecessor.id
                ));
            }
        }
        if decision.status == DecisionStatus::Rejected && decision.accepted_by.is_some() {
            return fail(format!(
                "rejected Room decision '{}' carries an accepted_by producer",
                decision.id
            ));
        }
        nodes.push(RoomDecisionNode {
            decision: decision.clone(),
            source_reply: reply,
            superseded_by: successors.get(&decision.id).cloned(),
        });
    }
    Ok(nodes)
}

fn finding_nodes(conn: &Connection, room_id: &str) -> Result<Vec<RoomFindingNode>, GraphError> {
    let mut nodes = Vec::new();
    for finding in rooms::findings_for_room_by_time(conn, room_id)? {
        if finding.room_id != room_id {
            return fail(format!("finding '{}' belongs to another Room", finding.id));
        }
        let (review_artifact, review_run) = match resolve_finding_source(conn, &finding) {
            Ok(source) => source,
            Err(ReferenceError::Invalid(text)) => return fail(text),
            Err(ReferenceError::Store(err)) => return Err(err.into()),
        };
        nodes.push(RoomFindingNode {
            finding,
            review_artifact,
            review_run,
        });
    }
    Ok(nodes)
}

/// Reconstruct and validate one Room's canonical graph (read-only).
pub fn build_room_graph(conn: &Connection, room_id: &str) -> Result<RoomGraph, GraphError> {
    let Some(room) = rooms::load_room(conn, room_id)? else {
        return fail(format!("Room '{room_id}' does not exist"));
    };
    let mut tasks: Vec<_> = rows::all_tasks(conn)?
        .into_iter()
        .filter(|t| t.room_id.as_deref() == Some(room_id))
        .collect();
    tasks.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    let mut plans = Vec::new();
    for task in &tasks {
        let chain = resolve_room_plan_chain(conn, room_id, &task.id)?;
        if !chain.nodes.is_empty() {
            plans.push(chain);
        }
    }
    Ok(RoomGraph {
        room,
        plans,
        decisions: decision_nodes(conn, room_id)?,
        findings: finding_nodes(conn, room_id)?,
    })
}
