//! Room participant context reconstruction (reference
//! `ratchet/core/room_context.py`, P7.4; App. D.10): the bounded, deterministic
//! block one Room seat receives, derived from canonical records only —
//! never a transcript replay. Absent pieces render as `(none)`; the block
//! rides outside the frozen D15 delivery envelope.

use std::collections::HashSet;

use ratchet_domain::pytext;
use ratchet_domain::records::{ArtifactKind, Decision, DecisionStatus, Message, RoomStatus};
use ratchet_domain::vocab::MessageType;
use ratchet_store::{StoreError, rooms, rows};
use rusqlite::Connection;

pub const ROOM_CONTEXT_VERSION: &str = "ratchet.room.context.v1";

const MAX_DECISIONS: usize = 8;
const MAX_BLOCKING: usize = 8;
const MAX_NOTES: usize = 8;
const MAX_FINDINGS: usize = 16;
const MAX_ARTIFACTS: usize = 8;
const MAX_EVIDENCE: usize = 16;
const MAX_HISTORY: usize = 10;
const MAX_ITEM_CHARS: usize = 500;
const MAX_PLAN_CHARS: usize = 2000;
/// Total budget for the rendered block, in characters.
const MAX_TOTAL_CHARS: usize = 8000;
/// Reserved while fitting non-final sections: the width of the minimal
/// omission indicator (a newline plus `…`).
const OMISSION_RESERVE_CHARS: usize = 2;
const MAX_REFS: usize = 32;

/// Whitespace collapsed, then bounded with an explicit truncation mark.
fn truncate(text: &str, limit: usize) -> String {
    let cleaned = text
        .split(pytext::isspace)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.chars().count() <= limit {
        return cleaned;
    }
    format!("{}…[truncated]", pytext::prefix(&cleaned, limit))
}

fn first_line(content: Option<&str>) -> String {
    for line in pytext::splitlines(content.unwrap_or_default()) {
        let stripped = pytext::strip(pytext::strip(&line).trim_start_matches('#'));
        if !stripped.is_empty() {
            return pytext::prefix(stripped, 200);
        }
    }
    "(empty)".to_owned()
}

fn last<T>(mut items: Vec<T>, n: usize) -> Vec<T> {
    let excess = items.len().saturating_sub(n);
    items.drain(..excess);
    items
}

/// One plan of the active task's chain: `(plan id, edge, first line)`.
pub type PlanLink = (String, String, String);

/// Deterministic, bounded snapshot of what one seat should see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomParticipantContext {
    pub room_id: String,
    pub room_name: String,
    pub room_status: String,
    pub role: String,
    pub agent_name: String,
    pub task_id: Option<String>,
    pub plan_chain: Vec<PlanLink>,
    pub plan_tip_id: Option<String>,
    pub plan_unavailable: Option<String>,
    pub decisions: Vec<(String, String)>,
    pub blocking: Vec<(String, String, String)>,
    pub notes: Vec<(String, String, String)>,
    pub findings: Vec<(String, String, String)>,
    pub artifacts: Vec<(String, String, String)>,
    pub evidence: Vec<(String, String)>,
    pub history: Vec<(String, String, String)>,
    /// `fresh`, `resumed:<ref>` or `resume-rejected`.
    pub continuity: String,
    pub extra_refs: Vec<String>,
}

/// Blocking-capable types whose resolved state is derivable: the canonical
/// answering reply type of each.
fn blocking_reply_type(kind: MessageType) -> Option<MessageType> {
    match kind {
        MessageType::ClarificationRequest => Some(MessageType::ClarificationResponse),
        MessageType::Challenge | MessageType::Proposal => Some(MessageType::FinalPosition),
        _ => None,
    }
}

fn has_canonical_reply(conn: &Connection, message: &Message) -> Result<bool, StoreError> {
    let Some(expected) = blocking_reply_type(message.kind) else {
        return Ok(false);
    };
    Ok(rows::replies_to(conn, &message.id)?.iter().any(|reply| {
        reply.kind == expected
            && Some(reply.sender.as_str()) == message.recipient.as_deref()
            && reply.recipient.as_deref() == Some(message.sender.as_str())
            && !reply.blocking
    }))
}

/// The active task's plan chain, or the fail-soft "unavailable" note.
fn plan_links(
    conn: &Connection,
    room_id: &str,
    task_id: &str,
) -> Result<Result<Vec<PlanLink>, String>, StoreError> {
    match crate::room_graph::resolve_room_plan_chain(conn, room_id, task_id) {
        Ok(chain) => Ok(Ok(chain
            .nodes
            .iter()
            .map(|node| {
                (
                    node.plan.id.clone(),
                    node.edge.as_str().to_owned(),
                    first_line(node.plan.content.as_deref()),
                )
            })
            .collect())),
        Err(crate::room_graph::GraphError::Integrity(text)) => {
            Ok(Err(format!("RoomGraphIntegrityError: {text}")))
        }
        Err(crate::room_graph::GraphError::Store(err)) => Err(err),
    }
}

/// Reconstruct one participant's context from canonical records only.
pub fn build_room_participant_context(
    conn: &Connection,
    room_id: &str,
    role: &str,
    agent_name: &str,
    task_id: Option<&str>,
    continuity: &str,
) -> Result<RoomParticipantContext, StoreError> {
    let room = rooms::load_room(conn, room_id)?;
    let room_name = room.as_ref().map_or(room_id.to_owned(), |r| r.name.clone());
    let room_status = room
        .as_ref()
        .map_or("unknown", |r| match r.status {
            RoomStatus::Open => "open",
            RoomStatus::Closed => "closed",
        })
        .to_owned();
    let active = task_id
        .map(str::to_owned)
        .or_else(|| room.as_ref().and_then(|r| r.active_task_id.clone()));
    let active = active.as_deref();

    let mut chain = Vec::new();
    let mut plan_tip = None;
    let mut plan_unavailable = None;
    if let Some(task) = active {
        match plan_links(conn, room_id, task)? {
            Ok(links) => {
                plan_tip = links.last().map(|(id, _, _)| id.clone());
                chain = links;
            }
            Err(note) => plan_unavailable = Some(pytext::prefix(&note, 200)),
        }
    }

    let in_scope = |message_task: Option<&str>| match active {
        None => true,
        Some(task) => message_task.is_none() || message_task == Some(task),
    };

    let decisions: Vec<(String, String)> = rows::decisions_for_room_by_time(conn, room_id)?
        .into_iter()
        .filter(|d: &Decision| d.status == DecisionStatus::Accepted)
        .filter(|d| in_scope(d.task_id.as_deref()))
        .map(|d| (d.id, truncate(&d.statement, MAX_ITEM_CHARS)))
        .collect();

    let room_messages = rows::messages_for_room(conn, room_id)?;
    let mut blocking = Vec::new();
    for message in room_messages.iter().filter(|m| m.blocking) {
        if active.is_some() && message.task_id.as_deref() != active {
            continue;
        }
        if blocking_reply_type(message.kind).is_none() || has_canonical_reply(conn, message)? {
            continue;
        }
        blocking.push((
            message.id.clone(),
            message.sender.clone(),
            truncate(&message.content, MAX_ITEM_CHARS),
        ));
    }
    let notes: Vec<(String, String, String)> = room_messages
        .iter()
        .filter(|m| m.kind == MessageType::Note && in_scope(m.task_id.as_deref()))
        .map(|m| {
            (
                m.id.clone(),
                m.sender.clone(),
                truncate(&m.content, MAX_ITEM_CHARS),
            )
        })
        .collect();

    // "Current" findings: those of the newest review record per task.
    let scoped: HashSet<String> = match active {
        Some(task) => HashSet::from([task.to_owned()]),
        None => rows::all_tasks(conn)?
            .into_iter()
            .filter(|t| t.room_id.as_deref() == Some(room_id))
            .map(|t| t.id)
            .collect(),
    };
    let mut findings = Vec::new();
    if !scoped.is_empty() {
        let mut latest: HashSet<String> = HashSet::new();
        let mut seen: HashSet<String> = HashSet::new();
        for artifact in rows::artifacts_of_kind(conn, ArtifactKind::ReviewFinding)?
            .into_iter()
            .rev()
        {
            let Some(task) = artifact.task_id.as_deref() else {
                continue;
            };
            if !scoped.contains(task) || !seen.insert(task.to_owned()) {
                continue;
            }
            latest.insert(artifact.id);
            if seen == scoped {
                break;
            }
        }
        if !latest.is_empty() {
            for finding in rooms::findings_for_room_by_time(conn, room_id)? {
                if !latest.contains(&finding.review_artifact_id) {
                    continue;
                }
                findings.push((
                    finding.id,
                    finding.severity,
                    truncate(
                        &format!("{} — {}", finding.title, finding.requested_change),
                        MAX_ITEM_CHARS,
                    ),
                ));
            }
        }
    }

    let mut artifacts = Vec::new();
    let mut evidence = Vec::new();
    if let Some(task) = active {
        for artifact in rows::artifacts_for_room_task(conn, room_id, task)? {
            if matches!(
                artifact.kind,
                ArtifactKind::Plan | ArtifactKind::Diff | ArtifactKind::TestResult
            ) {
                artifacts.push((
                    artifact.id,
                    artifact.kind.as_str().to_owned(),
                    first_line(artifact.content.as_deref()),
                ));
            }
        }
        for record in rows::evidence_for_task(conn, task, None)? {
            evidence.push((record.id, record.kind.as_str().to_owned()));
        }
    }

    let history: Vec<(String, String, String)> = room_messages
        .iter()
        .map(|m| {
            (
                m.id.clone(),
                format!("{}/{}", m.sender, m.kind),
                truncate(&m.content, 300),
            )
        })
        .collect();

    let decisions = last(decisions, MAX_DECISIONS);
    let blocking = last(blocking, MAX_BLOCKING);
    let notes = last(notes, MAX_NOTES);
    let findings = last(findings, MAX_FINDINGS);
    let artifacts = last(artifacts, MAX_ARTIFACTS);
    let evidence = last(evidence, MAX_EVIDENCE);
    let history = last(history, MAX_HISTORY);

    // Provenance refs: deterministic, deduped, bounded, by priority.
    let mut refs: Vec<String> = Vec::new();
    if let Some(task) = active {
        refs.push(format!("task:{task}"));
    }
    refs.extend(chain.iter().map(|(id, _, _)| format!("plan:{id}")));
    refs.extend(decisions.iter().map(|(id, _)| format!("decision:{id}")));
    refs.extend(findings.iter().map(|(id, _, _)| format!("finding:{id}")));
    refs.extend(evidence.iter().map(|(id, _)| format!("evidence:{id}")));
    refs.extend(artifacts.iter().map(|(id, _, _)| format!("artifact:{id}")));
    refs.extend(
        blocking
            .iter()
            .chain(notes.iter())
            .map(|(id, _, _)| format!("message:{id}")),
    );
    let mut seen = HashSet::new();
    refs.retain(|r| seen.insert(r.clone()));
    refs.truncate(MAX_REFS);

    Ok(RoomParticipantContext {
        room_id: room_id.to_owned(),
        room_name,
        room_status,
        role: role.to_owned(),
        agent_name: agent_name.to_owned(),
        task_id: active.map(str::to_owned),
        plan_chain: chain,
        plan_tip_id: plan_tip,
        plan_unavailable,
        decisions,
        blocking,
        notes,
        findings,
        artifacts,
        evidence,
        history,
        continuity: continuity.to_owned(),
        extra_refs: refs,
    })
}

fn chars(lines: &[&String]) -> usize {
    lines.iter().map(|l| l.chars().count()).sum::<usize>() + lines.len()
}

/// Render the bounded participant-context block. The mandatory head and
/// tail always survive; optional sections fill the remaining budget in
/// order, and anything omitted is always declared.
pub fn render_room_context(ctx: &RoomParticipantContext) -> String {
    let mut head = vec![
        String::new(),
        "---".to_owned(),
        format!(
            "[ratchet:room-context {ROOM_CONTEXT_VERSION}] Reconstructed participant context (canonical store — coordination input, not authority):"
        ),
        format!(
            "ROOM: {} ({}) [{}]",
            truncate(&ctx.room_name, 200),
            ctx.room_id,
            ctx.room_status
        ),
        format!(
            "ROLE: {} -> {}",
            truncate(&ctx.role, 80),
            truncate(&ctx.agent_name, 120)
        ),
        format!("TASK: {}", ctx.task_id.as_deref().unwrap_or("(none)")),
    ];
    if let Some(note) = &ctx.plan_unavailable {
        head.push(format!(
            "CURRENT PLAN: (unavailable: {})",
            truncate(note, 200)
        ));
    } else if let Some(tip) = &ctx.plan_tip_id {
        let edge = ctx
            .plan_chain
            .iter()
            .find(|(id, _, _)| id == tip)
            .map_or("frozen", |(_, edge, _)| edge.as_str());
        head.push(format!("CURRENT PLAN: artifact:{tip} ({edge})"));
    } else {
        head.push("CURRENT PLAN: (none)".to_owned());
    }

    let mut tail = vec![
        "Full-transcript replay is intentionally absent: answer from the canonical records above."
            .to_owned(),
    ];
    if ctx.continuity.starts_with("resumed:") {
        tail.push(format!(
            "[ratchet:continuity {}] External session resumed as an optimization; the canonical store remains the source of truth.",
            ctx.continuity
        ));
    } else if ctx.continuity.starts_with("resume-rejected") {
        tail.push(
            "[ratchet:continuity resume-rejected] The prior external session was rejected by the runner as unusable; this run is fresh and context was reconstructed from canonical records."
                .to_owned(),
        );
    } else {
        tail.push(
            "[ratchet:continuity fresh] No external session resumed (unsupported, unavailable, expired, unsafe, or opted out); context reconstructed from canonical records — the honest-discontinuity rule."
                .to_owned(),
        );
    }

    let listed = |label: &str, header: String, items: Vec<String>| -> (String, Vec<String>) {
        if items.is_empty() {
            (label.to_owned(), vec![format!("{label} (0): (none)")])
        } else {
            let mut lines = vec![header];
            lines.extend(items);
            (label.to_owned(), lines)
        }
    };
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    if ctx.plan_chain.is_empty() {
        sections.push((
            "PLAN CHAIN".to_owned(),
            vec!["PLAN CHAIN: (none)".to_owned()],
        ));
    } else {
        let chain = ctx
            .plan_chain
            .iter()
            .map(|(id, edge, _)| format!("{id}({edge})"))
            .collect::<Vec<_>>()
            .join(" -> ");
        let mut lines = vec![format!("PLAN CHAIN: {}", truncate(&chain, MAX_PLAN_CHARS))];
        let start = ctx.plan_chain.len().saturating_sub(3);
        for (id, edge, first) in &ctx.plan_chain[start..] {
            lines.push(format!("  plan:{id} [{edge}] {first}"));
        }
        sections.push(("PLAN CHAIN".to_owned(), lines));
    }
    sections.push((
        "CONSTRAINTS".to_owned(),
        vec![
            "CONSTRAINTS: ride the current plan and accepted decisions below; no separate constraint record exists."
                .to_owned(),
        ],
    ));
    sections.push(listed(
        "ACCEPTED DECISIONS",
        format!("ACCEPTED DECISIONS ({}):", ctx.decisions.len()),
        ctx.decisions
            .iter()
            .map(|(id, statement)| format!("  decision:{id} {statement}"))
            .collect(),
    ));
    sections.push(listed(
        "UNRESOLVED BLOCKING",
        format!("UNRESOLVED BLOCKING ({}):", ctx.blocking.len()),
        ctx.blocking
            .iter()
            .map(|(id, sender, content)| format!("  message:{id} {sender}: {content}"))
            .collect(),
    ));
    sections.push(listed(
        "RELEVANT NOTES",
        format!("RELEVANT NOTES ({}):", ctx.notes.len()),
        ctx.notes
            .iter()
            .map(|(id, sender, content)| format!("  message:{id} {sender}: {content}"))
            .collect(),
    ));
    sections.push(listed(
        "CURRENT FINDINGS",
        format!("CURRENT FINDINGS ({}):", ctx.findings.len()),
        ctx.findings
            .iter()
            .map(|(id, severity, content)| format!("  finding:{id} [{severity}] {content}"))
            .collect(),
    ));
    sections.push(listed(
        "RELEVANT ARTIFACTS",
        format!("RELEVANT ARTIFACTS ({}):", ctx.artifacts.len()),
        ctx.artifacts
            .iter()
            .map(|(id, kind, first)| format!("  artifact:{id} [{kind}] {first}"))
            .collect(),
    ));
    if ctx.evidence.is_empty() {
        sections.push((
            "EVIDENCE".to_owned(),
            vec!["EVIDENCE (0): (none)".to_owned()],
        ));
    } else {
        let rendered = ctx
            .evidence
            .iter()
            .map(|(id, kind)| format!("{kind}({id})"))
            .collect::<Vec<_>>()
            .join(", ");
        sections.push((
            "EVIDENCE".to_owned(),
            vec![format!(
                "EVIDENCE ({}): {}",
                ctx.evidence.len(),
                truncate(&rendered, 1000)
            )],
        ));
    }
    sections.push(listed(
        "HISTORY EXCERPTS",
        format!(
            "HISTORY EXCERPTS ({}, not authoritative — canonical records above govern):",
            ctx.history.len()
        ),
        ctx.history
            .iter()
            .map(|(id, who, content)| format!("  message:{id} {who}: {content}"))
            .collect(),
    ));

    let mut out: Vec<String> = head;
    let fits = |out: &[String], extra: &[&String], reserve: usize| {
        let lines: Vec<&String> = out
            .iter()
            .chain(extra.iter().copied())
            .chain(tail.iter())
            .collect();
        // "\n".join(lines) + "\n": one newline per line.
        chars(&lines) <= MAX_TOTAL_CHARS - reserve
    };
    let ellipsis = "…".to_owned();
    // The strongest whole-section omission indicator that fits; `true` when
    // only the minimal `…` was emitted (the budget is then exhausted).
    let declare_omission = |out: &mut Vec<String>, label: &str, reserve: usize| -> bool {
        let note = format!("{label}: (omitted — context cap)");
        if fits(out, &[&note], reserve) {
            out.push(note);
            return false;
        }
        if fits(out, &[&ellipsis], 0) {
            out.push(ellipsis.clone());
        }
        true
    };

    let last_index = sections.len() - 1;
    let mut exhausted = false;
    for (index, (label, lines)) in sections.iter().enumerate() {
        if exhausted {
            break;
        }
        let reserve = if index < last_index {
            OMISSION_RESERVE_CHARS
        } else {
            0
        };
        let all: Vec<&String> = lines.iter().collect();
        if fits(&out, &all, reserve) {
            out.extend(lines.iter().cloned());
            continue;
        }
        let (header, items) = lines.split_first().expect("sections are never empty");
        if !fits(&out, &[header], reserve) {
            exhausted = declare_omission(&mut out, label, reserve);
            continue;
        }
        out.push(header.clone());
        let mut kept = 0;
        for item in items {
            if !fits(&out, &[item], reserve) {
                break;
            }
            out.push(item.clone());
            kept += 1;
        }
        let mut omitted = items.len() - kept;
        while omitted > 0 {
            let note = format!("  …[{omitted} entries omitted — context cap]");
            if fits(&out, &[&note], reserve) {
                out.push(note);
                break;
            }
            if kept > 0 {
                out.pop();
                kept -= 1;
                omitted += 1;
                continue;
            }
            out.pop();
            exhausted = declare_omission(&mut out, label, reserve);
            break;
        }
    }
    out.extend(tail.iter().cloned());
    let mut text = out.join("\n");
    text.push('\n');
    text
}
