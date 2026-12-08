//! Schema migration statements v1..v9 copied from the reference
//! implementation (`relay/storage/db.py` at baeef7f3ef7d50585d8183c4550dd22d3250b1ed).
//!
//! GENERATED — do not edit by hand. The statements must stay byte-identical
//! to the reference so `sqlite_master` converges to the same schema
//! (SPEC App. E.5). Finalizers (v8) are ported by hand in `migrations.rs`.

pub const SCHEMA_VERSION: i64 = 9;

/// `MIGRATIONS[n - 1]` holds the statements that take a ledger from v(n-1) to vn.
pub const MIGRATIONS: [&[&str]; 9] = [
    // v1
    &[
        r#"
    CREATE TABLE workspaces (
        identity_key TEXT UNIQUE,
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        path TEXT,
        kind TEXT NOT NULL,
        created_at TEXT NOT NULL
    )
    "#,
        r#"
    CREATE TABLE rooms (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        workspace_id TEXT REFERENCES workspaces(id),
        members_json TEXT NOT NULL DEFAULT '[]',
        active_task_id TEXT,
        created_at TEXT NOT NULL
    )
    "#,
        r#"
    CREATE TABLE tasks (
        id TEXT PRIMARY KEY,
        title TEXT NOT NULL,
        state TEXT NOT NULL,
        room_id TEXT REFERENCES rooms(id),
        workspace_id TEXT REFERENCES workspaces(id),
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
    )
    "#,
        r#"
    CREATE TABLE runs (
        id TEXT PRIMARY KEY,
        task_id TEXT REFERENCES tasks(id),
        agent TEXT NOT NULL,
        role TEXT NOT NULL,
        model TEXT,
        status TEXT NOT NULL,
        input_size INTEGER,
        output_size INTEGER,
        cost_usd REAL,
        started_at TEXT NOT NULL,
        ended_at TEXT
    )
    "#,
        r#"CREATE INDEX idx_runs_status ON runs(status)"#,
        r#"
    CREATE TABLE messages (
        id TEXT PRIMARY KEY,
        sender TEXT NOT NULL,
        recipient TEXT,
        room_id TEXT REFERENCES rooms(id),
        task_id TEXT REFERENCES tasks(id),
        type TEXT NOT NULL,
        content TEXT NOT NULL,
        references_json TEXT NOT NULL DEFAULT '[]',
        created_at TEXT NOT NULL
    )
    "#,
        r#"
    CREATE TABLE artifacts (
        id TEXT PRIMARY KEY,
        task_id TEXT REFERENCES tasks(id),
        run_id TEXT REFERENCES runs(id),
        kind TEXT NOT NULL,
        content_ref TEXT,
        content TEXT,
        created_at TEXT NOT NULL
    )
    "#,
        r#"CREATE INDEX idx_artifacts_run ON artifacts(run_id)"#,
        r#"
    CREATE TABLE decisions (
        id TEXT PRIMARY KEY,
        statement TEXT NOT NULL,
        rationale TEXT,
        proposed_by TEXT,
        supported_by_json TEXT NOT NULL DEFAULT '[]',
        challenged_by_json TEXT NOT NULL DEFAULT '[]',
        verified_by TEXT,
        accepted_by TEXT,
        alternatives_considered_json TEXT NOT NULL DEFAULT '[]',
        primary_objection TEXT,
        status TEXT NOT NULL,
        room_id TEXT REFERENCES rooms(id),
        task_id TEXT REFERENCES tasks(id),
        created_at TEXT NOT NULL
    )
    "#,
        r#"
    CREATE TABLE approvals (
        id TEXT PRIMARY KEY,
        action TEXT NOT NULL,
        requested_by TEXT,
        reason TEXT,
        status TEXT NOT NULL,
        decided_by TEXT,
        decided_at TEXT,
        task_id TEXT REFERENCES tasks(id),
        created_at TEXT NOT NULL
    )
    "#,
        r#"
    CREATE TABLE tool_runs (
        id TEXT PRIMARY KEY,
        parent_run_id TEXT REFERENCES runs(id),
        tool TEXT NOT NULL,
        arguments_json TEXT NOT NULL DEFAULT '{}',
        status TEXT NOT NULL,
        result_ref TEXT,
        error TEXT,
        started_at TEXT NOT NULL,
        ended_at TEXT
    )
    "#,
        r#"
    CREATE TABLE evidence_records (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        task_id TEXT NOT NULL,
        run_id TEXT,
        tool_run_id TEXT,
        artifact_id TEXT,
        produced_by TEXT NOT NULL,
        created_at TEXT NOT NULL
    )
    "#,
        r#"CREATE INDEX idx_evidence_task_kind ON evidence_records(task_id, kind)"#,
        r#"
    CREATE TABLE event_log (
        sequence INTEGER PRIMARY KEY AUTOINCREMENT,
        room_id TEXT,
        task_id TEXT,
        sender TEXT,
        recipient TEXT,
        type TEXT NOT NULL,
        content TEXT NOT NULL,
        references_json TEXT NOT NULL DEFAULT '[]',
        created_at TEXT NOT NULL
    )
    "#,
        r#"CREATE INDEX idx_event_task ON event_log(task_id)"#,
        r#"CREATE TRIGGER IF NOT EXISTS event_log_no_update BEFORE UPDATE ON event_log BEGIN SELECT RAISE(ABORT, 'event_log is append-only'); END;"#,
        r#"CREATE TRIGGER IF NOT EXISTS event_log_no_delete BEFORE DELETE ON event_log BEGIN SELECT RAISE(ABORT, 'event_log is append-only'); END;"#,
        r#"CREATE TRIGGER IF NOT EXISTS evidence_records_no_update BEFORE UPDATE ON evidence_records BEGIN SELECT RAISE(ABORT, 'evidence_records is append-only'); END;"#,
        r#"CREATE TRIGGER IF NOT EXISTS evidence_records_no_delete BEFORE DELETE ON evidence_records BEGIN SELECT RAISE(ABORT, 'evidence_records is append-only'); END;"#,
    ],
    // v2
    &[
        r#"ALTER TABLE runs ADD COLUMN resolved_model TEXT"#,
        r#"ALTER TABLE runs ADD COLUMN adapter_version TEXT"#,
        r#"ALTER TABLE runs ADD COLUMN backend TEXT"#,
        r#"ALTER TABLE runs ADD COLUMN external_session_ref TEXT"#,
    ],
    // v3
    &[
        r#"ALTER TABLE messages ADD COLUMN blocking INTEGER NOT NULL DEFAULT 0"#,
        r#"ALTER TABLE messages ADD COLUMN recipient_role TEXT"#,
        r#"CREATE TRIGGER IF NOT EXISTS messages_no_update BEFORE UPDATE ON messages BEGIN SELECT RAISE(ABORT, 'messages is append-only'); END;"#,
        r#"CREATE TRIGGER IF NOT EXISTS messages_no_delete BEFORE DELETE ON messages BEGIN SELECT RAISE(ABORT, 'messages is append-only'); END;"#,
    ],
    // v4
    &[
        r#"ALTER TABLE messages ADD COLUMN run_id TEXT"#,
    ],
    // v5
    &[
        r#"ALTER TABLE messages ADD COLUMN reply_to_id TEXT"#,
        r#"CREATE INDEX IF NOT EXISTS idx_messages_reply_to ON messages(reply_to_id)"#,
        r#"CREATE UNIQUE INDEX IF NOT EXISTS idx_messages_unique_reply_run ON messages(reply_to_id, run_id) WHERE reply_to_id IS NOT NULL AND run_id IS NOT NULL"#,
    ],
    // v6
    &[
        r#"ALTER TABLE messages ADD COLUMN stage_key TEXT"#,
        r#"ALTER TABLE event_log ADD COLUMN stage_key TEXT"#,
        r#"CREATE INDEX idx_messages_stage_blocking ON messages(room_id, task_id, stage_key, blocking)"#,
        r#"CREATE INDEX idx_event_stage_type ON event_log(room_id, task_id, stage_key, type)"#,
    ],
    // v7
    &[
        r#"CREATE TABLE protocol_executions (
        id TEXT PRIMARY KEY,
        execution_key TEXT NOT NULL,
        room_id TEXT,
        task_id TEXT,
        topic TEXT NOT NULL,
        definition_snapshot TEXT NOT NULL,
        definition_digest TEXT NOT NULL,
        bindings_snapshot TEXT NOT NULL,
        runner_version TEXT NOT NULL,
        created_at TEXT NOT NULL,
        CHECK (room_id IS NOT NULL OR task_id IS NOT NULL)
    )"#,
        r#"CREATE UNIQUE INDEX idx_execution_both ON protocol_executions(execution_key, room_id, task_id) WHERE room_id IS NOT NULL AND task_id IS NOT NULL"#,
        r#"CREATE UNIQUE INDEX idx_execution_room ON protocol_executions(execution_key, room_id) WHERE room_id IS NOT NULL AND task_id IS NULL"#,
        r#"CREATE UNIQUE INDEX idx_execution_task ON protocol_executions(execution_key, task_id) WHERE room_id IS NULL AND task_id IS NOT NULL"#,
        r#"CREATE TRIGGER protocol_executions_no_update BEFORE UPDATE ON protocol_executions BEGIN SELECT RAISE(ABORT, 'protocol_executions is append-only'); END;"#,
        r#"CREATE TRIGGER protocol_executions_no_delete BEFORE DELETE ON protocol_executions BEGIN SELECT RAISE(ABORT, 'protocol_executions is append-only'); END;"#,
    ],
    // v8
    &[
        r#"ALTER TABLE workspaces ADD COLUMN active_room_id TEXT REFERENCES rooms(id)"#,
        r#"ALTER TABLE rooms ADD COLUMN status TEXT NOT NULL DEFAULT 'open'"#,
        r#"ALTER TABLE rooms ADD COLUMN updated_at TEXT"#,
        r#"ALTER TABLE rooms ADD COLUMN closed_at TEXT"#,
        r#"ALTER TABLE rooms ADD COLUMN name_key TEXT"#,
        r#"UPDATE rooms SET updated_at = created_at WHERE updated_at IS NULL"#,
        r#"CREATE INDEX idx_rooms_workspace_status ON rooms(workspace_id, status)"#,
        r#"CREATE TRIGGER rooms_name_key_required_insert BEFORE INSERT ON rooms WHEN NEW.workspace_id IS NOT NULL AND NEW.name_key IS NULL BEGIN SELECT RAISE(ABORT, 'workspace Room requires name_key'); END;"#,
        r#"CREATE TRIGGER rooms_name_key_required_update BEFORE UPDATE OF workspace_id, name_key ON rooms WHEN NEW.workspace_id IS NOT NULL AND NEW.name_key IS NULL BEGIN SELECT RAISE(ABORT, 'workspace Room requires name_key'); END;"#,
    ],
    // v9
    &[
        r#"ALTER TABLE artifacts ADD COLUMN room_id TEXT REFERENCES rooms(id)"#,
        r#"CREATE INDEX IF NOT EXISTS idx_artifacts_room ON artifacts(room_id, kind)"#,
        r#"ALTER TABLE decisions ADD COLUMN references_json TEXT NOT NULL DEFAULT '[]'"#,
        r#"ALTER TABLE decisions ADD COLUMN source_reply_id TEXT"#,
        r#"ALTER TABLE decisions ADD COLUMN supersedes_decision_id TEXT"#,
        r#"CREATE UNIQUE INDEX IF NOT EXISTS idx_decisions_source_reply ON decisions(source_reply_id) WHERE source_reply_id IS NOT NULL"#,
        r#"CREATE UNIQUE INDEX IF NOT EXISTS idx_decisions_supersedes ON decisions(supersedes_decision_id) WHERE supersedes_decision_id IS NOT NULL"#,
        r#"CREATE TRIGGER IF NOT EXISTS decisions_no_self_supersede_insert BEFORE INSERT ON decisions WHEN NEW.supersedes_decision_id IS NOT NULL AND NEW.supersedes_decision_id = NEW.id BEGIN SELECT RAISE(ABORT, 'a decision cannot supersede itself'); END;"#,
        r#"CREATE TRIGGER IF NOT EXISTS decisions_no_self_supersede_update BEFORE UPDATE OF supersedes_decision_id ON decisions WHEN NEW.supersedes_decision_id IS NOT NULL AND NEW.supersedes_decision_id = NEW.id BEGIN SELECT RAISE(ABORT, 'a decision cannot supersede itself'); END;"#,
        r#"
    CREATE TABLE findings (
        id TEXT PRIMARY KEY,
        room_id TEXT NOT NULL REFERENCES rooms(id),
        task_id TEXT NOT NULL REFERENCES tasks(id),
        review_artifact_id TEXT NOT NULL REFERENCES artifacts(id),
        review_run_id TEXT NOT NULL REFERENCES runs(id),
        source_finding_id TEXT NOT NULL,
        severity TEXT NOT NULL,
        title TEXT NOT NULL,
        description TEXT NOT NULL,
        requested_change TEXT NOT NULL,
        validation_expectation TEXT NOT NULL,
        location_json TEXT,
        created_at TEXT NOT NULL
    )
    "#,
        r#"CREATE UNIQUE INDEX idx_findings_review_source ON findings(review_artifact_id, source_finding_id)"#,
        r#"CREATE INDEX idx_findings_room ON findings(room_id, created_at, id)"#,
        r#"CREATE TRIGGER IF NOT EXISTS findings_no_update BEFORE UPDATE ON findings BEGIN SELECT RAISE(ABORT, 'findings is append-only'); END;"#,
        r#"CREATE TRIGGER IF NOT EXISTS findings_no_delete BEFORE DELETE ON findings BEGIN SELECT RAISE(ABORT, 'findings is append-only'); END;"#,
    ],
];

/// Versions whose statements are followed by a hand-ported finalizer.
pub const FINALIZED_VERSIONS: &[i64] = &[8];
