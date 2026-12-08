//! Rooms and protocol executions (reference `save_model/load_model/
//! all_models` for `Room` and `ProtocolExecution`), plus the scoped reads
//! protocol facts and ledger revisions are computed from.

use ratchet_domain::json::{Json, parse_strict};
use ratchet_domain::pyjson::dumps_str;
use ratchet_domain::records::{
    EventLogEntry, EventType, Finding, ProtocolExecution, Room, RoomMember, RoomStatus,
};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{Result, StoreError, rows};

fn invalid(what: &str, value: &str) -> StoreError {
    StoreError::InvalidRow(format!("{what} '{value}'"))
}

// ---------------------------------------------------------------------------
// Rooms
// ---------------------------------------------------------------------------

const ROOM_COLUMNS: &str = "id, name, workspace_id, members_json, active_task_id, status, \
    updated_at, closed_at, created_at";

/// `json.dumps` of the members list (`[{"agent": ..., "role": ...}]`).
fn members_json(members: &[RoomMember]) -> String {
    let items: Vec<String> = members
        .iter()
        .map(|m| {
            let agent = dumps_str(&m.agent);
            let role = dumps_str(&m.role);
            match &m.model {
                Some(model) => format!(
                    "{{\"agent\": {agent}, \"model\": {}, \"role\": {role}}}",
                    dumps_str(model)
                ),
                None => format!("{{\"agent\": {agent}, \"role\": {role}}}"),
            }
        })
        .collect();
    format!("[{}]", items.join(", "))
}

fn decode_members(text: &str) -> Result<Vec<RoomMember>> {
    let bad = || invalid("room members", text);
    let Ok(Json::Array(items)) = parse_strict(text, 16) else {
        return Err(bad());
    };
    items
        .iter()
        .map(|item| match (item.get("agent"), item.get("role")) {
            (Some(Json::Str(agent)), Some(Json::Str(role))) => Ok(RoomMember {
                agent: agent.clone(),
                role: role.clone(),
                model: match item.get("model") {
                    Some(Json::Str(model)) => Some(model.clone()),
                    None | Some(Json::Null) => None,
                    _ => return Err(bad()),
                },
            }),
            _ => Err(bad()),
        })
        .collect()
}

/// Insert a Room; a workspace-bound Room also stores its name key.
pub fn insert_room(conn: &Connection, room: &Room) -> Result<()> {
    let name_key = room
        .workspace_id
        .as_ref()
        .map(|_| ratchet_domain::vocab::room_name_key(&room.name));
    conn.execute(
        &format!(
            "INSERT INTO rooms ({ROOM_COLUMNS}, name_key) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        ),
        params![
            room.id,
            room.name,
            room.workspace_id,
            members_json(&room.members),
            room.active_task_id,
            room.status.as_str(),
            room.updated_at,
            room.closed_at,
            room.created_at,
            name_key,
        ],
    )?;
    Ok(())
}

type RoomRow = (
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    String,
    Option<String>,
    Option<String>,
    String,
);

fn room_row(row: &Row<'_>) -> rusqlite::Result<RoomRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
    ))
}

fn finish_room(row: RoomRow) -> Result<Room> {
    let (
        id,
        name,
        workspace_id,
        members,
        active_task_id,
        status,
        updated_at,
        closed_at,
        created_at,
    ) = row;
    Ok(Room {
        id,
        name,
        workspace_id,
        members: decode_members(&members)?,
        active_task_id,
        status: RoomStatus::parse(&status).ok_or_else(|| invalid("room status", &status))?,
        updated_at: updated_at.unwrap_or_else(|| created_at.clone()),
        closed_at,
        created_at,
    })
}

pub fn load_room(conn: &Connection, id: &str) -> Result<Option<Room>> {
    conn.query_row(
        &format!("SELECT {ROOM_COLUMNS} FROM rooms WHERE id = ?"),
        [id],
        room_row,
    )
    .optional()?
    .map(finish_room)
    .transpose()
}

/// A workspace's Rooms, most recently updated first.
pub fn rooms_for_workspace(conn: &Connection, workspace_id: &str) -> Result<Vec<Room>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {ROOM_COLUMNS} FROM rooms WHERE workspace_id = ? \
         ORDER BY updated_at DESC, created_at DESC, id ASC"
    ))?;
    let rows = stmt
        .query_map([workspace_id], room_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(finish_room).collect()
}

/// A workspace's current Room id; `None` when the workspace does not exist.
pub fn workspace_active_room(
    conn: &Connection,
    workspace_id: &str,
) -> Result<Option<Option<String>>> {
    Ok(conn
        .query_row(
            "SELECT active_room_id FROM workspaces WHERE id = ?",
            [workspace_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?)
}

/// Rewrite every column of a Room (reference `update_model`), including the
/// name key of a workspace-bound Room.
pub fn update_room(conn: &Connection, room: &Room) -> Result<()> {
    let name_key = room
        .workspace_id
        .as_ref()
        .map(|_| ratchet_domain::vocab::room_name_key(&room.name));
    let changed = conn.execute(
        "UPDATE rooms SET id = ?, name = ?, workspace_id = ?, members_json = ?,          active_task_id = ?, status = ?, updated_at = ?, closed_at = ?, created_at = ?,          name_key = COALESCE(?, name_key) WHERE id = ?",
        params![
            room.id,
            room.name,
            room.workspace_id,
            members_json(&room.members),
            room.active_task_id,
            room.status.as_str(),
            room.updated_at,
            room.closed_at,
            room.created_at,
            name_key,
            room.id,
        ],
    )?;
    if changed == 0 {
        return Err(StoreError::InvalidRow(format!(
            "Room '{}' not found",
            room.id
        )));
    }
    Ok(())
}

pub fn set_active_room(conn: &Connection, workspace_id: &str, room_id: Option<&str>) -> Result<()> {
    conn.execute(
        "UPDATE workspaces SET active_room_id = ? WHERE id = ?",
        params![room_id, workspace_id],
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Protocol executions (append-only)
// ---------------------------------------------------------------------------

const EXECUTION_COLUMNS: &str = "id, execution_key, room_id, task_id, topic, \
    definition_snapshot, definition_digest, bindings_snapshot, runner_version, created_at";

pub fn insert_execution(conn: &Connection, e: &ProtocolExecution) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO protocol_executions ({EXECUTION_COLUMNS}) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        ),
        params![
            e.id,
            e.execution_key,
            e.room_id,
            e.task_id,
            e.topic,
            e.definition_snapshot,
            e.definition_digest,
            e.bindings_snapshot,
            e.runner_version,
            e.created_at,
        ],
    )?;
    Ok(())
}

fn execution_row(row: &Row<'_>) -> rusqlite::Result<ProtocolExecution> {
    Ok(ProtocolExecution {
        id: row.get(0)?,
        execution_key: row.get(1)?,
        room_id: row.get(2)?,
        task_id: row.get(3)?,
        topic: row.get(4)?,
        definition_snapshot: row.get(5)?,
        definition_digest: row.get(6)?,
        bindings_snapshot: row.get(7)?,
        runner_version: row.get(8)?,
        created_at: row.get(9)?,
    })
}

fn query_executions(
    conn: &Connection,
    clause: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<ProtocolExecution>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {EXECUTION_COLUMNS} FROM protocol_executions {clause}"
    ))?;
    let rows = stmt
        .query_map(args, execution_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn load_execution(conn: &Connection, id: &str) -> Result<Option<ProtocolExecution>> {
    Ok(query_executions(conn, "WHERE id = ?", [id])?
        .into_iter()
        .next())
}

/// Up to two executions whose id starts with `prefix`, compared literally
/// (SQL wildcard characters match only themselves).
pub fn executions_by_prefix(conn: &Connection, prefix: &str) -> Result<Vec<ProtocolExecution>> {
    query_executions(
        conn,
        "WHERE substr(id, 1, ?) = ? ORDER BY rowid ASC LIMIT 2",
        params![prefix.chars().count() as i64, prefix],
    )
}

pub fn execution_for_key(
    conn: &Connection,
    execution_key: &str,
    room_id: Option<&str>,
    task_id: Option<&str>,
) -> Result<Option<ProtocolExecution>> {
    Ok(query_executions(
        conn,
        "WHERE execution_key = ? AND room_id IS ? AND task_id IS ? ORDER BY rowid ASC",
        params![execution_key, room_id, task_id],
    )?
    .into_iter()
    .next())
}

/// The most recent executions first (`created_at DESC, rowid DESC`).
pub fn recent_executions(conn: &Connection, limit: usize) -> Result<Vec<ProtocolExecution>> {
    query_executions(
        conn,
        &format!("ORDER BY created_at DESC, rowid DESC LIMIT {limit}"),
        [],
    )
}

// ---------------------------------------------------------------------------
// Scoped reads
// ---------------------------------------------------------------------------

/// Events in an exact room/task scope except one type, by sequence.
pub fn scope_events_excluding(
    conn: &Connection,
    room_id: Option<&str>,
    task_id: Option<&str>,
    excluded: EventType,
) -> Result<Vec<EventLogEntry>> {
    Ok(rows::all_events(conn)?
        .into_iter()
        .filter(|e| {
            e.room_id.as_deref() == room_id && e.task_id.as_deref() == task_id && e.kind != excluded
        })
        .collect())
}

/// Message ids in an exact room/task scope, sorted by id.
pub fn message_ids_in_scope(
    conn: &Connection,
    room_id: Option<&str>,
    task_id: Option<&str>,
) -> Result<Vec<String>> {
    let mut stmt =
        conn.prepare("SELECT id FROM messages WHERE room_id IS ? AND task_id IS ? ORDER BY id")?;
    let ids = stmt
        .query_map(params![room_id, task_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids)
}

/// The stored status of one run, when the run exists.
pub fn run_status(conn: &Connection, id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT status FROM runs WHERE id = ?", [id], |row| {
            row.get::<_, String>(0)
        })
        .optional()?)
}

/// Delivery markers stamped with one stage key in an exact scope.
pub fn count_stage_deliveries(
    conn: &Connection,
    room_id: Option<&str>,
    task_id: Option<&str>,
    stage_key: &str,
) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM event_log WHERE room_id IS ? AND task_id IS ? \
         AND stage_key = ? AND type = ?",
        params![
            room_id,
            task_id,
            stage_key,
            EventType::MessageDelivered.as_str()
        ],
        |row| row.get(0),
    )?)
}

/// Senders of blocking messages stamped with one stage key.
pub fn stage_blocking_senders(
    conn: &Connection,
    room_id: Option<&str>,
    task_id: Option<&str>,
    stage_key: &str,
) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT sender FROM messages WHERE room_id IS ? AND task_id IS ? \
         AND stage_key = ? AND blocking = 1",
    )?;
    let senders = stmt
        .query_map(params![room_id, task_id, stage_key], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(senders)
}

// ---------------------------------------------------------------------------
// Findings (append-only)
// ---------------------------------------------------------------------------

const FINDING_COLUMNS: &str = "id, room_id, task_id, review_artifact_id, review_run_id,     source_finding_id, severity, title, description, requested_change,     validation_expectation, location_json, created_at";

pub fn insert_finding(conn: &Connection, f: &Finding) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO findings ({FINDING_COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        ),
        params![
            f.id,
            f.room_id,
            f.task_id,
            f.review_artifact_id,
            f.review_run_id,
            f.source_finding_id,
            f.severity,
            f.title,
            f.description,
            f.requested_change,
            f.validation_expectation,
            f.location_json,
            f.created_at,
        ],
    )?;
    Ok(())
}

fn finding_row(row: &Row<'_>) -> rusqlite::Result<Finding> {
    Ok(Finding {
        id: row.get(0)?,
        room_id: row.get(1)?,
        task_id: row.get(2)?,
        review_artifact_id: row.get(3)?,
        review_run_id: row.get(4)?,
        source_finding_id: row.get(5)?,
        severity: row.get(6)?,
        title: row.get(7)?,
        description: row.get(8)?,
        requested_change: row.get(9)?,
        validation_expectation: row.get(10)?,
        location_json: row.get(11)?,
        created_at: row.get(12)?,
    })
}

pub fn load_finding(conn: &Connection, id: &str) -> Result<Option<Finding>> {
    Ok(query_findings(conn, "WHERE id = ?", id)?.into_iter().next())
}

/// A Room's findings in insertion order.
pub fn findings_for_room(conn: &Connection, room_id: &str) -> Result<Vec<Finding>> {
    query_findings(conn, "WHERE room_id = ? ORDER BY rowid ASC", room_id)
}

/// A Room's findings oldest first (`created_at ASC, rowid ASC`).
pub fn findings_for_room_by_time(conn: &Connection, room_id: &str) -> Result<Vec<Finding>> {
    query_findings(
        conn,
        "WHERE room_id = ? ORDER BY created_at ASC, rowid ASC",
        room_id,
    )
}

fn query_findings(conn: &Connection, clause: &str, arg: &str) -> Result<Vec<Finding>> {
    let mut stmt = conn.prepare(&format!("SELECT {FINDING_COLUMNS} FROM findings {clause}"))?;
    let rows = stmt
        .query_map([arg], finding_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
