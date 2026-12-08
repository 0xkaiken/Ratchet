//! Read-only access to a workspace ledger (`.ratchet/ratchet.sqlite3`).

use std::path::Path;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};

#[derive(Debug)]
pub struct Ledger {
    conn: Connection,
}

impl Ledger {
    pub fn open(path: &Path) -> Ledger {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .unwrap_or_else(|err| panic!("open ledger {}: {err}", path.display()));
        Ledger { conn }
    }

    /// Every row of `table` in insertion (rowid) order, as JSON objects.
    pub fn rows(&self, table: &str) -> Vec<Map<String, Value>> {
        let sql = format!("SELECT * FROM \"{table}\" ORDER BY rowid");
        let mut stmt = self
            .conn
            .prepare(&sql)
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        let columns: Vec<String> = stmt
            .column_names()
            .iter()
            .map(|c| (*c).to_owned())
            .collect();
        let rows = stmt
            .query_map([], |row| {
                let mut object = Map::new();
                for (i, column) in columns.iter().enumerate() {
                    object.insert(column.clone(), to_json(row.get_ref(i)?));
                }
                Ok(object)
            })
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        rows.map(|row| row.expect("read ledger row")).collect()
    }

    pub fn count(&self, table: &str) -> usize {
        self.rows(table).len()
    }

    /// Schema (DDL with collapsed whitespace), `user_version` and all rows.
    pub fn dump(&self) -> Value {
        let user_version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("read user_version");

        let mut stmt = self
            .conn
            .prepare(
                "SELECT type, name, tbl_name, sql FROM sqlite_master \
                 WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_stat%' \
                 ORDER BY type, name",
            )
            .expect("read schema");
        let schema: Vec<Value> = stmt
            .query_map([], |row| {
                let sql: String = row.get(3)?;
                Ok(json!({
                    "type": row.get::<_, String>(0)?,
                    "name": row.get::<_, String>(1)?,
                    "table": row.get::<_, String>(2)?,
                    "sql": sql.split_whitespace().collect::<Vec<_>>().join(" "),
                }))
            })
            .expect("read schema rows")
            .map(|row| row.expect("schema row"))
            .collect();

        let mut tables = Map::new();
        for entry in &schema {
            if entry["type"] == "table" {
                let name = entry["name"].as_str().unwrap_or_default().to_owned();
                let rows = self.rows(&name).into_iter().map(Value::Object).collect();
                tables.insert(name, Value::Array(rows));
            }
        }
        json!({ "user_version": user_version, "schema": schema, "tables": tables })
    }
}

fn to_json(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => {
            json!({ "blob_hex": b.iter().map(|x| format!("{x:02x}")).collect::<String>() })
        }
    }
}
