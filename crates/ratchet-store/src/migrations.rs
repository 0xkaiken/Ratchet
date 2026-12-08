//! Migration runner (reference `ratchet.storage.db.migrate`): each version in
//! its own `BEGIN IMMEDIATE` transaction, statements then finalizer then
//! `PRAGMA user_version`.

use std::collections::{HashMap, HashSet};

use ratchet_domain::vocab::room_name_key;
use rusqlite::{Connection, params};

use crate::migrations_generated::{FINALIZED_VERSIONS, MIGRATIONS, SCHEMA_VERSION};
use crate::{Result, StoreError};

pub(crate) fn migrate(conn: &mut Connection) -> Result<i64> {
    let mut current: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if current > SCHEMA_VERSION {
        return Err(StoreError::NewerSchema {
            found: current,
            supported: SCHEMA_VERSION,
        });
    }
    for version in (current + 1)..=SCHEMA_VERSION {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let index = usize::try_from(version - 1).unwrap_or_default();
        for statement in MIGRATIONS[index] {
            tx.execute_batch(statement)?;
        }
        if FINALIZED_VERSIONS.contains(&version) {
            finalize(&tx, version)?;
        }
        tx.execute_batch(&format!("PRAGMA user_version = {version}"))?;
        tx.commit()?;
        current = version;
    }
    Ok(current)
}

fn finalize(conn: &Connection, version: i64) -> Result<()> {
    match version {
        8 => finalize_v8(conn),
        other => Err(StoreError::InvalidRow(format!(
            "no finalizer for schema v{other}"
        ))),
    }
}

/// v8: repair legacy duplicate Room names (case/Unicode-insensitively, per
/// workspace) before the workspace-local unique name index is installed.
fn finalize_v8(conn: &Connection) -> Result<()> {
    let rows: Vec<(String, String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT id, workspace_id, name, created_at FROM rooms \
             WHERE workspace_id IS NOT NULL ORDER BY workspace_id, created_at, id",
        )?;
        let mapped = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        mapped.collect::<rusqlite::Result<_>>()?
    };

    let mut reserved: HashMap<&str, HashSet<String>> = HashMap::new();
    for (_, workspace_id, name) in &rows {
        reserved
            .entry(workspace_id)
            .or_default()
            .insert(room_name_key(name));
    }

    let mut seen: HashMap<&str, HashSet<String>> = HashMap::new();
    for (id, workspace_id, name) in &rows {
        let used = seen.entry(workspace_id).or_default();
        let folded = room_name_key(name);
        if !used.contains(&folded) {
            used.insert(folded);
            continue;
        }
        let taken = reserved.get(workspace_id.as_str());
        let mut suffix = 2;
        let (candidate, candidate_folded) = loop {
            let candidate = format!("{name} ({suffix})");
            let folded = room_name_key(&candidate);
            if !taken.is_some_and(|t| t.contains(&folded)) && !used.contains(&folded) {
                break (candidate, folded);
            }
            suffix += 1;
        };
        conn.execute(
            "UPDATE rooms SET name = ? WHERE id = ?",
            params![candidate, id],
        )?;
        used.insert(candidate_folded);
    }

    let named: Vec<(String, String)> = {
        let mut stmt = conn.prepare("SELECT id, name FROM rooms WHERE workspace_id IS NOT NULL")?;
        let mapped = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        mapped.collect::<rusqlite::Result<_>>()?
    };
    for (id, name) in named {
        conn.execute(
            "UPDATE rooms SET name_key = ? WHERE id = ?",
            params![room_name_key(&name), id],
        )?;
    }

    conn.execute_batch(
        "CREATE UNIQUE INDEX idx_rooms_workspace_name_key \
         ON rooms(workspace_id, name_key) WHERE workspace_id IS NOT NULL",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A v7 ledger with case-colliding Room names migrates to unique names,
    /// exactly as the reference `_finalize_v8` renames them.
    #[test]
    fn v8_repairs_colliding_room_names() {
        let mut conn = Connection::open_in_memory().expect("open");
        for statements in &MIGRATIONS[..7] {
            for statement in *statements {
                conn.execute_batch(statement).expect("apply");
            }
        }
        conn.execute_batch(
            "PRAGMA user_version = 7;
             INSERT INTO workspaces (id, name, kind, created_at) VALUES ('w', 'w', 'folder', 't');
             INSERT INTO rooms (id, name, workspace_id, created_at) VALUES ('a', 'Plan', 'w', '1');
             INSERT INTO rooms (id, name, workspace_id, created_at) VALUES ('b', 'PLAN', 'w', '2');
             INSERT INTO rooms (id, name, workspace_id, created_at) VALUES ('c', 'plan (2)', 'w', '3');",
        )
        .expect("seed v7");

        assert_eq!(migrate(&mut conn).expect("migrate"), SCHEMA_VERSION);

        let names: Vec<(String, String)> = conn
            .prepare("SELECT name, name_key FROM rooms ORDER BY id")
            .expect("prepare")
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query")
            .collect::<rusqlite::Result<_>>()
            .expect("rows");
        assert_eq!(
            names,
            vec![
                ("Plan".to_owned(), "plan".to_owned()),
                ("PLAN (3)".to_owned(), "plan (3)".to_owned()),
                ("plan (2)".to_owned(), "plan (2)".to_owned()),
            ]
        );
    }
}
