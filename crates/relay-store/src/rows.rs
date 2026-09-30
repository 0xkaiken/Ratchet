//! Typed row access for the task lifecycle records (reference
//! `SqliteRelayStore.save_model/update_model/load_model/all_models`).
//! Column order follows the reference models' field order.

use relay_domain::json::{Json, parse_strict};
use relay_domain::lifecycle::validate_provenance;
use relay_domain::records::{
    Approval, Artifact, ArtifactKind, EventLogEntry, EventType, EvidenceRecord, Run, RunStatus,
    Task, ToolRun,
};
use relay_domain::vocab::{Action, AgentRole, ApprovalStatus, EvidenceKind, TaskState};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{Result, StoreError};

fn invalid(what: &str, value: &str) -> StoreError {
    StoreError::InvalidRow(format!("{what} '{value}'"))
}

fn parse<T>(parser: fn(&str) -> Option<T>, what: &str, value: String) -> Result<T> {
    parser(&value).ok_or_else(|| invalid(what, &value))
}

// ---------------------------------------------------------------------------
// Tasks
// ---------------------------------------------------------------------------

const TASK_COLUMNS: &str = "id, title, state, room_id, workspace_id, created_at, updated_at";

fn task_row(row: &Row<'_>) -> rusqlite::Result<(Task, String)> {
    Ok((
        Task {
            id: row.get(0)?,
            title: row.get(1)?,
            state: TaskState::Created,
            room_id: row.get(3)?,
            workspace_id: row.get(4)?,
            created_at: row.get(5)?,
            updated_at: row.get(6)?,
        },
        row.get(2)?,
    ))
}

fn finish_task((mut task, state): (Task, String)) -> Result<Task> {
    task.state = parse(TaskState::parse, "task state", state)?;
    Ok(task)
}

pub fn insert_task(conn: &Connection, task: &Task) -> Result<()> {
    conn.execute(
        &format!("INSERT INTO tasks ({TASK_COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?)"),
        params![
            task.id,
            task.title,
            task.state.as_str(),
            task.room_id,
            task.workspace_id,
            task.created_at,
            task.updated_at
        ],
    )?;
    Ok(())
}

pub fn update_task(conn: &Connection, task: &Task) -> Result<()> {
    let changed = conn.execute(
        "UPDATE tasks SET id = ?, title = ?, state = ?, room_id = ?, workspace_id = ?, created_at = ?, updated_at = ? WHERE id = ?",
        params![task.id, task.title, task.state.as_str(), task.room_id, task.workspace_id, task.created_at, task.updated_at, task.id],
    )?;
    if changed == 0 {
        return Err(StoreError::InvalidRow(format!(
            "Task '{}' not found",
            task.id
        )));
    }
    Ok(())
}

pub fn load_task(conn: &Connection, id: &str) -> Result<Option<Task>> {
    conn.query_row(
        &format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?"),
        [id],
        task_row,
    )
    .optional()?
    .map(finish_task)
    .transpose()
}

/// Tasks newest first (`created_at DESC, rowid DESC`), optionally limited.
pub fn recent_tasks(conn: &Connection, limit: Option<usize>) -> Result<Vec<Task>> {
    let limit = limit.map_or(String::new(), |n| format!(" LIMIT {n}"));
    let mut stmt = conn.prepare(&format!(
        "SELECT {TASK_COLUMNS} FROM tasks ORDER BY created_at DESC, rowid DESC{limit}"
    ))?;
    let rows = stmt
        .query_map([], task_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(finish_task).collect()
}

pub fn all_tasks(conn: &Connection) -> Result<Vec<Task>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {TASK_COLUMNS} FROM tasks ORDER BY rowid ASC"
    ))?;
    let rows = stmt
        .query_map([], task_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(finish_task).collect()
}

// ---------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------

const RUN_COLUMNS: &str = "id, task_id, agent, role, model, status, input_size, output_size, cost_usd, \
    resolved_model, adapter_version, backend, external_session_ref, started_at, ended_at";

fn run_row(row: &Row<'_>) -> rusqlite::Result<(Run, String, String)> {
    Ok((
        Run {
            id: row.get(0)?,
            task_id: row.get(1)?,
            agent: row.get(2)?,
            role: AgentRole::Researcher,
            model: row.get(4)?,
            status: RunStatus::Running,
            input_size: row.get(6)?,
            output_size: row.get(7)?,
            cost_usd: row.get(8)?,
            resolved_model: row.get(9)?,
            adapter_version: row.get(10)?,
            backend: row.get(11)?,
            external_session_ref: row.get(12)?,
            started_at: row.get(13)?,
            ended_at: row.get(14)?,
        },
        row.get(3)?,
        row.get(5)?,
    ))
}

/// Runs keep the role as stored text; roles outside the vocabulary are
/// refused (the reference stores `role` as a free string but only ever
/// writes vocabulary values).
fn finish_run((mut run, role, status): (Run, String, String)) -> Result<Run> {
    run.role = parse(AgentRole::parse, "run role", role)?;
    run.status = parse(RunStatus::parse, "run status", status)?;
    Ok(run)
}

pub fn load_run(conn: &Connection, id: &str) -> Result<Option<Run>> {
    conn.query_row(
        &format!("SELECT {RUN_COLUMNS} FROM runs WHERE id = ?"),
        [id],
        run_row,
    )
    .optional()?
    .map(finish_run)
    .transpose()
}

pub fn runs_for_task(conn: &Connection, task_id: &str) -> Result<Vec<Run>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {RUN_COLUMNS} FROM runs WHERE task_id = ? ORDER BY rowid ASC"
    ))?;
    let rows = stmt
        .query_map([task_id], run_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(finish_run).collect()
}

// ---------------------------------------------------------------------------
// Artifacts
// ---------------------------------------------------------------------------

const ARTIFACT_COLUMNS: &str =
    "id, task_id, room_id, run_id, kind, content_ref, content, created_at";

fn artifact_row(row: &Row<'_>) -> rusqlite::Result<(Artifact, String)> {
    Ok((
        Artifact {
            id: row.get(0)?,
            task_id: row.get(1)?,
            room_id: row.get(2)?,
            run_id: row.get(3)?,
            kind: ArtifactKind::Other,
            content_ref: row.get(5)?,
            content: row.get(6)?,
            created_at: row.get(7)?,
        },
        row.get(4)?,
    ))
}

fn finish_artifact((mut artifact, kind): (Artifact, String)) -> Result<Artifact> {
    artifact.kind = parse(ArtifactKind::parse, "artifact kind", kind)?;
    Ok(artifact)
}

fn query_artifacts(conn: &Connection, clause: &str, args: &[&str]) -> Result<Vec<Artifact>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {ARTIFACT_COLUMNS} FROM artifacts {clause}"
    ))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), artifact_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(finish_artifact).collect()
}

pub fn load_artifact(conn: &Connection, id: &str) -> Result<Option<Artifact>> {
    Ok(query_artifacts(conn, "WHERE id = ?", &[id])?
        .into_iter()
        .next())
}

pub fn artifacts_for_task_kind(
    conn: &Connection,
    task_id: &str,
    kind: ArtifactKind,
) -> Result<Vec<Artifact>> {
    query_artifacts(
        conn,
        "WHERE task_id = ? AND kind = ? ORDER BY rowid ASC",
        &[task_id, kind.as_str()],
    )
}

pub fn artifacts_for_run_kind(
    conn: &Connection,
    run_id: &str,
    kind: ArtifactKind,
) -> Result<Vec<Artifact>> {
    query_artifacts(
        conn,
        "WHERE run_id = ? AND kind = ? ORDER BY rowid ASC",
        &[run_id, kind.as_str()],
    )
}

/// `relay inspect` order: `created_at ASC, rowid ASC`.
pub fn artifacts_for_task(conn: &Connection, task_id: &str) -> Result<Vec<Artifact>> {
    query_artifacts(
        conn,
        "WHERE task_id = ? ORDER BY created_at ASC, rowid ASC",
        &[task_id],
    )
}

// ---------------------------------------------------------------------------
// Evidence
// ---------------------------------------------------------------------------

const EVIDENCE_COLUMNS: &str =
    "id, kind, task_id, run_id, tool_run_id, artifact_id, produced_by, created_at";

fn evidence_row(row: &Row<'_>) -> rusqlite::Result<(EvidenceRecord, String)> {
    Ok((
        EvidenceRecord {
            id: row.get(0)?,
            kind: EvidenceKind::ContextCollected,
            task_id: row.get(2)?,
            run_id: row.get(3)?,
            tool_run_id: row.get(4)?,
            artifact_id: row.get(5)?,
            produced_by: row.get(6)?,
            created_at: row.get(7)?,
        },
        row.get(1)?,
    ))
}

fn finish_evidence((mut record, kind): (EvidenceRecord, String)) -> Result<EvidenceRecord> {
    record.kind = parse(EvidenceKind::parse, "evidence kind", kind)?;
    Ok(record)
}

/// Record evidence through the provenance contract (reference
/// `SqliteEvidenceStore.record`): an identical re-record is a no-op, a
/// conflicting one is refused.
pub fn record_evidence(conn: &Connection, record: &EvidenceRecord) -> Result<()> {
    validate_provenance(record).map_err(|e| StoreError::InvalidRow(e.0))?;
    let existing = conn
        .query_row(
            &format!("SELECT {EVIDENCE_COLUMNS} FROM evidence_records WHERE id = ?"),
            [&record.id],
            evidence_row,
        )
        .optional()?
        .map(finish_evidence)
        .transpose()?;
    if let Some(existing) = existing {
        if &existing == record {
            return Ok(());
        }
        return Err(StoreError::InvalidRow(format!(
            "evidence record '{}' already exists with different content",
            record.id
        )));
    }
    conn.execute(
        &format!(
            "INSERT INTO evidence_records ({EVIDENCE_COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?)"
        ),
        params![
            record.id,
            record.kind.as_str(),
            record.task_id,
            record.run_id,
            record.tool_run_id,
            record.artifact_id,
            record.produced_by,
            record.created_at
        ],
    )?;
    Ok(())
}

pub fn evidence_for_task(
    conn: &Connection,
    task_id: &str,
    kind: Option<EvidenceKind>,
) -> Result<Vec<EvidenceRecord>> {
    let rows = match kind {
        None => {
            let mut stmt = conn.prepare(&format!(
                "SELECT {EVIDENCE_COLUMNS} FROM evidence_records WHERE task_id = ? ORDER BY rowid ASC"
            ))?;
            stmt.query_map([task_id], evidence_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        }
        Some(kind) => {
            let mut stmt = conn.prepare(&format!(
                "SELECT {EVIDENCE_COLUMNS} FROM evidence_records WHERE task_id = ? AND kind = ? ORDER BY rowid ASC"
            ))?;
            stmt.query_map([task_id, kind.as_str()], evidence_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        }
    };
    rows.into_iter().map(finish_evidence).collect()
}

// ---------------------------------------------------------------------------
// Approvals
// ---------------------------------------------------------------------------

const APPROVAL_COLUMNS: &str =
    "id, action, requested_by, reason, status, decided_by, decided_at, task_id, created_at";

pub fn insert_approval(conn: &Connection, a: &Approval) -> Result<()> {
    conn.execute(
        &format!("INSERT INTO approvals ({APPROVAL_COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)"),
        params![
            a.id,
            a.action.as_str(),
            a.requested_by,
            a.reason,
            a.status.as_str(),
            a.decided_by,
            a.decided_at,
            a.task_id,
            a.created_at
        ],
    )?;
    Ok(())
}

pub fn update_approval(conn: &Connection, a: &Approval) -> Result<()> {
    conn.execute(
        "UPDATE approvals SET id = ?, action = ?, requested_by = ?, reason = ?, status = ?, decided_by = ?, decided_at = ?, task_id = ?, created_at = ? WHERE id = ?",
        params![a.id, a.action.as_str(), a.requested_by, a.reason, a.status.as_str(), a.decided_by, a.decided_at, a.task_id, a.created_at, a.id],
    )?;
    Ok(())
}

pub fn all_approvals(conn: &Connection) -> Result<Vec<Approval>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {APPROVAL_COLUMNS} FROM approvals ORDER BY rowid ASC"
    ))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                Approval {
                    id: row.get(0)?,
                    action: Action::EditFiles,
                    requested_by: row.get(2)?,
                    reason: row.get(3)?,
                    status: ApprovalStatus::Pending,
                    decided_by: row.get(5)?,
                    decided_at: row.get(6)?,
                    task_id: row.get(7)?,
                    created_at: row.get(8)?,
                },
                row.get::<_, String>(1)?,
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(mut a, action, status)| {
            a.action = parse(Action::parse, "approval action", action)?;
            a.status = parse(ApprovalStatus::parse, "approval status", status)?;
            Ok(a)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Tool runs
// ---------------------------------------------------------------------------

const TOOL_RUN_COLUMNS: &str =
    "id, parent_run_id, tool, arguments_json, status, result_ref, error, started_at, ended_at";

pub fn insert_tool_run(conn: &Connection, t: &ToolRun) -> Result<()> {
    conn.execute(
        &format!("INSERT INTO tool_runs ({TOOL_RUN_COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)"),
        params![
            t.id,
            t.parent_run_id,
            t.tool,
            t.arguments_json,
            t.status.as_str(),
            t.result_ref,
            t.error,
            t.started_at,
            t.ended_at
        ],
    )?;
    Ok(())
}

pub fn update_tool_run(conn: &Connection, t: &ToolRun) -> Result<()> {
    conn.execute(
        "UPDATE tool_runs SET id = ?, parent_run_id = ?, tool = ?, arguments_json = ?, status = ?, result_ref = ?, error = ?, started_at = ?, ended_at = ? WHERE id = ?",
        params![t.id, t.parent_run_id, t.tool, t.arguments_json, t.status.as_str(), t.result_ref, t.error, t.started_at, t.ended_at, t.id],
    )?;
    Ok(())
}

pub fn load_tool_run(conn: &Connection, id: &str) -> Result<Option<ToolRun>> {
    conn.query_row(
        &format!("SELECT {TOOL_RUN_COLUMNS} FROM tool_runs WHERE id = ?"),
        [id],
        |row| {
            Ok((
                ToolRun {
                    id: row.get(0)?,
                    parent_run_id: row.get(1)?,
                    tool: row.get(2)?,
                    arguments_json: row.get(3)?,
                    status: RunStatus::Running,
                    result_ref: row.get(5)?,
                    error: row.get(6)?,
                    started_at: row.get(7)?,
                    ended_at: row.get(8)?,
                },
                row.get::<_, String>(4)?,
            ))
        },
    )
    .optional()?
    .map(|(mut t, status)| {
        t.status = parse(RunStatus::parse, "tool run status", status)?;
        Ok(t)
    })
    .transpose()
}

// ---------------------------------------------------------------------------
// Event log
// ---------------------------------------------------------------------------

fn decode_references(text: &str) -> Result<Vec<String>> {
    match parse_strict(text, 64) {
        Ok(Json::Array(items)) => items
            .into_iter()
            .map(|i| match i {
                Json::Str(s) => Ok(s),
                _ => Err(invalid("event reference", text)),
            })
            .collect(),
        _ => Err(invalid("event references", text)),
    }
}

fn events(conn: &Connection, clause: &str, args: &[&str]) -> Result<Vec<EventLogEntry>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT sequence, stage_key, room_id, task_id, sender, recipient, type, content, references_json, created_at FROM event_log {clause}"
    ))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(
            |(
                sequence,
                stage_key,
                room_id,
                task_id,
                sender,
                recipient,
                kind,
                content,
                refs,
                created_at,
            )| {
                Ok(EventLogEntry {
                    sequence: Some(sequence),
                    stage_key,
                    room_id,
                    task_id,
                    sender,
                    recipient,
                    kind: parse(EventType::parse, "event type", kind)?,
                    content,
                    references: decode_references(&refs)?,
                    created_at,
                })
            },
        )
        .collect()
}

pub fn all_events(conn: &Connection) -> Result<Vec<EventLogEntry>> {
    events(conn, "ORDER BY sequence ASC", &[])
}

pub fn events_of_type(conn: &Connection, kind: EventType) -> Result<Vec<EventLogEntry>> {
    events(
        conn,
        "WHERE type = ? ORDER BY sequence ASC",
        &[kind.as_str()],
    )
}

pub fn events_of_type_for_task(
    conn: &Connection,
    kind: EventType,
    task_id: &str,
) -> Result<Vec<EventLogEntry>> {
    events(
        conn,
        "WHERE type = ? AND task_id = ? ORDER BY sequence ASC",
        &[kind.as_str(), task_id],
    )
}

// ---------------------------------------------------------------------------
// Messages (only what later slices' records need detecting)
// ---------------------------------------------------------------------------

pub fn count_messages_for_task(conn: &Connection, task_id: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM messages WHERE task_id = ?",
        [task_id],
        |row| row.get(0),
    )?)
}
