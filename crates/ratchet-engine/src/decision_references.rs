//! Scope-checked canonical decision citations (reference
//! `ratchet/core/decision_references.py` and `finding_integrity.py`), shared
//! by decision writers (planner signals, Room decisions) and readers (the
//! Room graph).

use ratchet_domain::lifecycle::validate_provenance;
use ratchet_domain::records::{Artifact, ArtifactKind, Decision, EventType, Finding, Run};
use ratchet_store::{StoreError, rooms, rows};
use rusqlite::Connection;

const REFERENCE_TYPES: &[&str] = &[
    "message", "finding", "plan", "artifact", "evidence", "decision",
];

/// Why a citation (or a finding's source) is invalid; the message is the
/// reference's exception text.
#[derive(Debug, thiserror::Error)]
pub enum ReferenceError {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

fn invalid<T>(message: String) -> Result<T, ReferenceError> {
    Err(ReferenceError::Invalid(message))
}

/// The exact review artifact and run behind a Room finding (reference
/// `resolve_finding_source`).
pub fn resolve_finding_source(
    conn: &Connection,
    finding: &Finding,
) -> Result<(Artifact, Run), ReferenceError> {
    let task = rows::load_task(conn, &finding.task_id)?;
    if !task.is_some_and(|t| t.room_id.as_deref() == Some(finding.room_id.as_str())) {
        return invalid(format!(
            "finding '{}' names a task outside its Room",
            finding.id
        ));
    }
    // Review artifacts are task-scoped (the build never stamps a Room on
    // them); the task check above already binds them to the finding's Room.
    // The reference demands `room_id == finding.room_id`, which no real
    // review artifact satisfies (known divergence, plan §12).
    let artifact = rows::load_artifact(conn, &finding.review_artifact_id)?.filter(|a| {
        a.kind == ArtifactKind::ReviewFinding
            && a.task_id.as_deref() == Some(finding.task_id.as_str())
            && a.room_id
                .as_deref()
                .is_none_or(|room| room == finding.room_id)
    });
    let Some(artifact) = artifact else {
        return invalid(format!(
            "finding '{}' names a foreign review artifact",
            finding.id
        ));
    };
    let run = rows::load_run(conn, &finding.review_run_id)?
        .filter(|r| artifact.run_id.as_deref() == Some(r.id.as_str()));
    let Some(run) = run else {
        return invalid(format!(
            "finding '{}' names a foreign review run",
            finding.id
        ));
    };
    let finding_ref = format!("finding:{}", finding.id);
    let markers: Vec<_> = rows::events_of_type(conn, EventType::FindingRecorded)?
        .into_iter()
        .filter(|e| e.room_id.as_deref() == Some(finding.room_id.as_str()))
        .filter(|e| e.references.contains(&finding_ref))
        .collect();
    let artifact_ref = format!("artifact:{}", artifact.id);
    match markers.as_slice() {
        [marker]
            if marker.task_id.as_deref() == Some(finding.task_id.as_str())
                && marker.references.contains(&artifact_ref) =>
        {
            Ok((artifact, run))
        }
        _ => invalid(format!(
            "finding '{}' has no valid review marker",
            finding.id
        )),
    }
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

/// One explicit citation (reference `validate_decision_reference`).
pub fn validate_decision_reference(
    conn: &Connection,
    decision: &Decision,
    reference: &str,
    seen: &[String],
) -> Result<(), ReferenceError> {
    let (kind, record_id) = match reference.split_once(':') {
        Some((kind, id)) if !id.is_empty() && REFERENCE_TYPES.contains(&kind) => (kind, id),
        _ => return invalid(format!("invalid decision reference '{reference}'")),
    };
    let valid = match kind {
        "message" => match rows::load_message(conn, record_id)? {
            Some(m) => in_scope(
                conn,
                decision,
                m.task_id.as_deref(),
                m.room_id.as_deref(),
                false,
            )?,
            None => false,
        },
        "finding" => match rooms::load_finding(conn, record_id)? {
            Some(f) if in_scope(conn, decision, Some(&f.task_id), Some(&f.room_id), false)? => {
                resolve_finding_source(conn, &f)?;
                true
            }
            _ => false,
        },
        "plan" | "artifact" => match rows::load_artifact(conn, record_id)? {
            Some(a) if kind != "plan" || a.kind == ArtifactKind::Plan => in_scope(
                conn,
                decision,
                a.task_id.as_deref(),
                a.room_id.as_deref(),
                false,
            )?,
            _ => false,
        },
        "evidence" => {
            let record = rows::load_evidence(conn, record_id)?;
            if let Some(record) = &record
                && let Err(err) = validate_provenance(record)
            {
                return invalid(format!(
                    "invalid evidence provenance for '{reference}': {err}"
                ));
            }
            match record {
                Some(record) => evidence_in_scope(conn, decision, &record)?,
                None => false,
            }
        }
        _ => match rows::load_decision(conn, record_id)? {
            Some(record)
                if record.id != decision.id
                    && !seen.contains(&record.id)
                    && in_scope(
                        conn,
                        decision,
                        record.task_id.as_deref(),
                        record.room_id.as_deref(),
                        false,
                    )? =>
            {
                let mut deeper = seen.to_vec();
                deeper.push(record.id.clone());
                for child in record
                    .references
                    .iter()
                    .filter(|r| r.starts_with("decision:"))
                {
                    validate_decision_reference(conn, decision, child, &deeper)?;
                }
                true
            }
            _ => false,
        },
    };
    if valid {
        Ok(())
    } else {
        invalid(format!(
            "missing, foreign, or cyclic decision reference '{reference}'"
        ))
    }
}

fn evidence_in_scope(
    conn: &Connection,
    decision: &Decision,
    record: &ratchet_domain::records::EvidenceRecord,
) -> Result<bool, StoreError> {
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
        let parent = match rows::load_tool_run(conn, tool_run_id)?.and_then(|t| t.parent_run_id) {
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

/// Every citation of `decision`, and its task/Room scope.
pub fn validate_decision_references(
    conn: &Connection,
    decision: &Decision,
) -> Result<(), ReferenceError> {
    if let Some(task_id) = &decision.task_id
        && !rows::load_task(conn, task_id)?.is_some_and(|t| t.room_id == decision.room_id)
    {
        return invalid("decision task and Room scope disagree".to_owned());
    }
    for reference in &decision.references {
        validate_decision_reference(conn, decision, reference, &[])?;
    }
    Ok(())
}
