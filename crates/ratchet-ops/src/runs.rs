//! `history` (reference `ratchet/cli/main.py::history`): persisted runs, or
//! one run in full detail. Read-only.

use std::path::Path;

use ratchet_domain::records::{Artifact, EventLogEntry, Run};
use ratchet_store::rows;

use crate::OpsError;
use crate::tasks::open_store;

/// One run with its artifacts and the events that reference it.
#[derive(Debug, Clone)]
pub struct RunDetail {
    pub run: Run,
    pub artifacts: Vec<Artifact>,
    pub events: Vec<EventLogEntry>,
}

/// The `limit` most recent runs, newest first.
pub fn history(root: &Path, limit: usize) -> Result<Vec<Run>, OpsError> {
    let store = open_store(root)?;
    Ok(rows::recent_runs(store.conn(), limit)?)
}

/// One run in full detail; `None` when no run has that exact id.
pub fn run_detail(root: &Path, run_id: &str) -> Result<Option<RunDetail>, OpsError> {
    let store = open_store(root)?;
    let conn = store.conn();
    let Some(run) = rows::load_run(conn, run_id)? else {
        return Ok(None);
    };
    Ok(Some(RunDetail {
        artifacts: rows::artifacts_for_run(conn, &run.id)?,
        events: rows::events_referencing(conn, &format!("run:{}", run.id))?,
        run,
    }))
}
