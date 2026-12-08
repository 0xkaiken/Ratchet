//! Row writers for runs, artifacts and the event log (reference
//! `SqliteRatchetStore.save_model/update_model` and `EventLogWriter.record`).
//! Every function takes a `&Connection` so it composes inside
//! [`crate::Store::transaction`].

use ratchet_domain::pyjson::dumps_str_list;
use ratchet_domain::records::{Artifact, EventLogEntry, Run};
use rusqlite::{Connection, params};

use crate::{Result, StoreError};

pub fn insert_run(conn: &Connection, run: &Run) -> Result<()> {
    conn.execute(
        "INSERT INTO runs (id, task_id, agent, role, model, status, input_size, output_size, \
         cost_usd, resolved_model, adapter_version, backend, external_session_ref, started_at, \
         ended_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            run.id,
            run.task_id,
            run.agent,
            run.role.as_str(),
            run.model,
            run.status.as_str(),
            run.input_size,
            run.output_size,
            run.cost_usd,
            run.resolved_model,
            run.adapter_version,
            run.backend,
            run.external_session_ref,
            run.started_at,
            run.ended_at,
        ],
    )?;
    Ok(())
}

pub fn update_run(conn: &Connection, run: &Run) -> Result<()> {
    let changed = conn.execute(
        "UPDATE runs SET id = ?, task_id = ?, agent = ?, role = ?, model = ?, status = ?, \
         input_size = ?, output_size = ?, cost_usd = ?, resolved_model = ?, adapter_version = ?, \
         backend = ?, external_session_ref = ?, started_at = ?, ended_at = ? WHERE id = ?",
        params![
            run.id,
            run.task_id,
            run.agent,
            run.role.as_str(),
            run.model,
            run.status.as_str(),
            run.input_size,
            run.output_size,
            run.cost_usd,
            run.resolved_model,
            run.adapter_version,
            run.backend,
            run.external_session_ref,
            run.started_at,
            run.ended_at,
            run.id,
        ],
    )?;
    if changed == 0 {
        return Err(StoreError::InvalidRow(format!(
            "Run '{}' not found",
            run.id
        )));
    }
    Ok(())
}

pub fn insert_artifact(conn: &Connection, artifact: &Artifact) -> Result<()> {
    conn.execute(
        "INSERT INTO artifacts (id, task_id, room_id, run_id, kind, content_ref, content, \
         created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            artifact.id,
            artifact.task_id,
            artifact.room_id,
            artifact.run_id,
            artifact.kind.as_str(),
            artifact.content_ref,
            artifact.content,
            artifact.created_at,
        ],
    )?;
    Ok(())
}

/// Append one event; returns its store-assigned `sequence`.
pub fn insert_event(conn: &Connection, entry: &EventLogEntry) -> Result<i64> {
    if entry.sequence.is_some() {
        return Err(StoreError::InvalidRow(
            "event sequence is assigned by the store on insert".to_owned(),
        ));
    }
    conn.execute(
        "INSERT INTO event_log (room_id, task_id, sender, recipient, type, content, \
         references_json, created_at, stage_key) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            entry.room_id,
            entry.task_id,
            entry.sender,
            entry.recipient,
            entry.kind.as_str(),
            entry.content,
            dumps_str_list(&entry.references),
            entry.created_at,
            entry.stage_key,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}
