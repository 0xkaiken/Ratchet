//! Decision provenance (SPEC §27 P8): `relay why` explains one canonical
//! decision from persisted records only — its promotion exchange, authoring
//! runs, delivery binding, citations, supersession and every link the ledger
//! does not hold — as text or the `relay.decision.provenance.v1` envelope.
//! It opens the ledger read-only and refuses records that contradict their
//! own provenance.

use std::path::{Path, PathBuf};

use relay_e2e::scripts::{codex_edit, codex_step, plan_step, review_pass, signal};
use relay_e2e::{Oracle, Slice, fake_harness_path, yaml_path};
use serde_json::{Value, json};

const PLAN: &str = "## Goal\nGreet.\n## Steps\n1. Write hello.txt\n## Files\nhello.txt\n## Verification\nhello.txt contains hello";

fn harness(name: &str, script: &Path, grant: &str) -> String {
    format!(
        "  {name}:\n    backend: harness\n    adapter: codex_cli\n    harness:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      grant: {grant}\n      timeout_seconds: 30\n",
        exe = yaml_path(&fake_harness_path()),
        script = yaml_path(script),
    )
}

fn write_script(o: &Oracle, name: &str, steps: Vec<Value>) -> PathBuf {
    let path = o.scratch(name);
    std::fs::write(&path, json!({ "steps": steps }).to_string()).expect("write script");
    let _ = std::fs::remove_file(format!("{}.count", path.display()));
    path
}

fn rows_where(o: &Oracle, table: &str, column: &str, value: &str) -> Vec<String> {
    o.ledger()
        .rows(table)
        .iter()
        .filter(|row| row[column] == value)
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect()
}

fn ids(o: &Oracle, table: &str) -> Vec<String> {
    o.ledger()
        .rows(table)
        .iter()
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect()
}

/// `relay why <id> --json`, parsed.
fn why_json(o: &mut Oracle, id: &str) -> Value {
    let step = o.relay_exact(&["why", id, "--json"]);
    assert_eq!(step.exit_code, 0, "{step:?}");
    serde_json::from_str(step.stdout.trim()).expect("provenance json")
}

fn refs(nodes: &Value) -> Vec<String> {
    nodes
        .as_array()
        .map(|nodes| {
            nodes
                .iter()
                .filter_map(|n| n["provenance_ref"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// A planner decision promoted inside a build: the challenge/reply exchange,
/// both authoring runs and the delivery binding are all on record.
#[test]
fn why_build_decision() {
    let Some(mut o) = Oracle::start("why_build_decision", Slice::R7(1)) else {
        return;
    };
    let decision = json!({
        "schema_version": "relay.planner_decision.v1",
        "outcome": "accept",
        "plan_effect": "supersede",
        "statement": "Greet politely.",
        "rationale": "The reviewer is right.",
        "revised_plan": "## Goal\nGreet politely.\n## Steps\n1. Write hello.txt\n## Files\nhello.txt\n## Verification\nhello.txt contains hello",
        "references": []
    });
    let codex = write_script(
        &o,
        "codex.json",
        vec![
            plan_step(),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            codex_step(&signal(
                "challenge",
                "planner",
                "The plan never asks for politeness.",
            )),
            review_pass(),
        ],
    );
    let planner = write_script(&o, "planner.json", vec![codex_step(&decision.to_string())]);
    let exe = yaml_path(&fake_harness_path());
    o.write(".gitignore", ".relay/\n");
    o.write("README.md", "# demo\n");
    o.write(
        "relay.yaml",
        &format!(
            "agents:\n{}{}verification:\n  program: {exe}\n  args: ['--fake-check', 'hello.txt', 'hello']\n  timeout_seconds: 30\nroles:\n  planner: pl\n",
            harness("codex", &codex, "workspace_write"),
            harness("pl", &planner, "read_only"),
        ),
    );
    o.git_commit_all("initial");
    assert_eq!(o.relay(&["init"]).exit_code, 0);
    let build = o.relay(&["build", "Create hello.txt", "--agent", "codex"]);
    assert_eq!(build.exit_code, 0, "{build:?}");

    let id = ids(&o, "decisions")[0].clone();
    let text = o.relay(&["why", &id[..8]]);
    assert_eq!(text.exit_code, 0, "{text:?}");
    for expected in [
        "[accepted]: Greet politely.",
        "Reason: The reviewer is right.",
        "Proposed by: codex",
        "Accepted by: pl",
        "Proposal: ",
        "Decision graph:",
        "rebuttal: (unrecorded)",
    ] {
        assert!(text.stdout.contains(expected), "{expected}: {text:?}");
    }
    let view = why_json(&mut o, &id);
    assert_eq!(view["version"], "relay.decision.provenance.v1");
    assert_eq!(view["exchange"]["proposal_type"], "challenge");
    assert_eq!(view["exchange"]["runs"]["proposal"]["agent"], "codex");
    assert_eq!(view["exchange"]["runs"]["reply"]["agent"], "pl");
    assert_eq!(view["events"]["delivery_binding_type"], "message_delivered");
    assert_eq!(refs(&view["graph"]["nodes"]["objection"]).len(), 1);
    assert_eq!(view["gaps"], json!([]));
    o.finish();
}

fn decision_reply(outcome: &str, statement: &str, extra: &Value) -> Value {
    let mut payload = json!({
        "schema_version": "relay.room_decision.v1",
        "outcome": outcome,
        "statement": statement,
    });
    if let (Some(target), Some(fields)) = (payload.as_object_mut(), extra.as_object()) {
        target.extend(fields.clone());
    }
    codex_step(&payload.to_string())
}

/// Room decisions: plan and message citations, a rejected alternative and
/// a supersession chain, each explained from both ends.
#[test]
fn why_room_decisions() {
    let Some(mut o) = Oracle::start("why_room_decisions", Slice::R7(1)) else {
        return;
    };
    let script = write_script(&o, "script.json", vec![codex_step(PLAN)]);
    o.write(".gitignore", ".relay/\n");
    o.write("README.md", "# demo\n");
    o.write(
        "relay.yaml",
        &format!(
            "agents:\n{}{}roles:\n  planner: pl\n  implementer: codex\n",
            harness("pl", &script, "read_only"),
            harness("codex", &script, "workspace_write"),
        ),
    );
    o.git_commit_all("initial");
    assert_eq!(o.relay(&["init"]).exit_code, 0);
    assert_eq!(o.relay(&["room", "create", "Build Room"]).exit_code, 0);
    let ask = [
        "room",
        "ask",
        "@planner",
        "Plan the greeting.",
        "--by",
        "utku",
    ];
    assert_eq!(o.relay(&ask).exit_code, 0);
    let question = rows_where(&o, "messages", "sender", "human:utku")[0].clone();
    let plan_reply = rows_where(&o, "messages", "sender", "pl")[0].clone();
    let freeze = [
        "room",
        "freeze",
        "Build Room",
        "--by",
        "utku",
        "--from-message",
        &plan_reply,
    ];
    assert_eq!(o.relay(&freeze).exit_code, 0);
    let plan = rows_where(&o, "artifacts", "kind", "plan")[0].clone();

    let decide = |o: &mut Oracle, step: Value, question: &str| {
        write_script(o, "script.json", vec![step]);
        let decided = o.relay(&["room", "decide", "@planner", question, "--by", "utku"]);
        assert_eq!(decided.exit_code, 0, "{decided:?}");
        ids(o, "decisions").last().cloned().expect("decision")
    };
    let first = decide(
        &mut o,
        decision_reply(
            "accept",
            "Keep the greeting short.",
            &json!({
                "rationale": "Short greetings read faster.",
                "references": [format!("plan:{plan}"), format!("message:{question}")]
            }),
        ),
        "Short?",
    );
    let rejected = decide(
        &mut o,
        decision_reply("reject", "Shout the greeting.", &json!({})),
        "Loud?",
    );
    let successor = decide(
        &mut o,
        decision_reply(
            "accept",
            "Keep it short but polite.",
            &json!({
                "supersedes_decision_id": first,
                "references": [format!("decision:{rejected}")]
            }),
        ),
        "Polite?",
    );

    let superseded = o.relay(&["why", &first]);
    assert_eq!(superseded.exit_code, 0, "{superseded:?}");
    for expected in [
        "[superseded]: Keep the greeting short.",
        "Exchange: ",
        &format!("Cited plan:{plan} [plan] by "),
        &format!(
            "Cited message:{question} [clarification_request] by human:utku: Plan the greeting."
        ),
        "Superseded by: ",
    ] {
        assert!(
            superseded.stdout.contains(expected),
            "{expected}: {superseded:?}"
        );
    }
    let view = why_json(&mut o, &first);
    assert_eq!(view["supersession"]["successor_id"], json!(successor));
    assert_eq!(view["events"]["delivery_binding_type"], "message_delivered");

    let rejection = o.relay(&["why", &rejected]);
    assert_eq!(rejection.exit_code, 0, "{rejection:?}");
    assert!(
        rejection.stdout.contains("Accepted by: not applicable"),
        "{rejection:?}"
    );
    let view = why_json(&mut o, &rejected);
    assert_eq!(view["decision"]["status"], "rejected");

    let text = o.relay(&["why", &successor[..8]]);
    assert_eq!(text.exit_code, 0, "{text:?}");
    assert!(
        text.stdout
            .contains(&format!("Alternatives: decision:{rejected}")),
        "{text:?}"
    );
    let view = why_json(&mut o, &successor);
    assert_eq!(view["supersession"]["predecessor_id"], json!(first));
    let mut expected = vec![
        format!("decision:{rejected}"),
        format!("decision:{successor}"),
    ];
    expected.sort();
    assert_eq!(refs(&view["graph"]["nodes"]["decision"]), expected);
    o.finish();
}

const TS: &str = "2026-01-01T00:00:00+00:00";

/// A decision row; `columns` and `values` add further columns, each
/// starting with `, `.
fn decision_row(id: &str, statement: &str, status: &str, columns: &str, values: &str) -> String {
    format!(
        "INSERT INTO decisions (id, statement, status, created_at{columns}) \
         VALUES ('{id}', '{statement}', '{status}', '{TS}'{values});"
    )
}

fn event_row(room: &str, kind: &str, references: &[String]) -> String {
    format!(
        "INSERT INTO event_log (room_id, sender, type, content, references_json, created_at) \
         VALUES ('{room}', 'relay:legacy', '{kind}', 'legacy {kind}', '{}', '{TS}');",
        serde_json::to_string(references).expect("references"),
    )
}

/// Decisions an older Relay recorded without their exchange: canonical
/// fields on the row, no events, or events that name the exchange without a
/// `source_reply_id`. Every missing link is reported as a gap.
#[test]
fn why_missing_historical_links() {
    let Some(mut o) = Oracle::start("why_missing_historical_links", Slice::R7(1)) else {
        return;
    };
    o.write(
        "relay.yaml",
        "agents:\n  pl:\n    backend: api\n    adapter: openai_compatible\n    model: oracle-model\n    base_url: http://127.0.0.1:9/v1\nroles:\n  planner: pl\n  implementer: pl\n",
    );
    assert_eq!(o.relay(&["init"]).exit_code, 0);
    assert_eq!(o.relay(&["room", "create", "Design"]).exit_code, 0);
    let send = |o: &mut Oracle, kind: &str, content: &str| {
        let step = o.relay_exact(&[
            "message-send",
            "@planner",
            content,
            "--by",
            "utku",
            "--room",
            "Design",
            "--type",
            kind,
        ]);
        assert_eq!(step.exit_code, 0, "{step:?}");
        ids(o, "messages").last().cloned().expect("message")
    };
    let proposal = send(&mut o, "proposal", "Adopt architecture B.");
    let challenge = send(&mut o, "challenge", "B costs a migration.");
    let opinion = send(&mut o, "opinion", "B is simpler to run.");
    let room = ids(&o, "rooms")[0].clone();

    let rejected = "a1".repeat(16);
    let legacy = "b2".repeat(16);
    let recovered = "c3".repeat(16);
    let reply = "d4".repeat(16);
    let in_room = format!(", '{room}'");
    o.ledger_sql(&[
        decision_row(&rejected, "Architecture A", "rejected", ", room_id", &in_room),
        decision_row(
            &legacy,
            "Architecture B",
            "accepted",
            ", room_id, rationale, supported_by_json, challenged_by_json, verified_by, \
             alternatives_considered_json, primary_objection, references_json",
            &format!(
                "{in_room}, 'Lower migration risk', '[\"GPT\", \"DeepSeek\"]', '[\"Claude\"]', \
                 'Codex', '[\"Architecture A\"]', 'Migration cost', \
                 '[\"message:{proposal}\", \"message:{challenge}\", \"message:{opinion}\", \"decision:{rejected}\"]'"
            ),
        ),
        // A reply without an authoring run, named only by the events.
        format!(
            "INSERT INTO messages (id, sender, recipient, room_id, type, content, created_at, reply_to_id) \
             VALUES ('{reply}', 'pl', 'human:utku', '{room}', 'final_position', 'B, with a staged migration.', '{TS}', '{proposal}');"
        ),
        decision_row(
            &recovered,
            "Stage the migration",
            "accepted",
            ", room_id",
            &in_room,
        ),
        event_row(
            &room,
            "decision_proposed",
            &[
                format!("decision:{recovered}"),
                format!("message:{proposal}"),
                format!("message:{reply}"),
            ],
        ),
        event_row(
            &room,
            "decision_accepted",
            &[
                format!("decision:{recovered}"),
                format!("message:{proposal}"),
                format!("message:{reply}"),
            ],
        ),
    ]
    .concat());

    let text = o.relay(&["why", &legacy]);
    assert_eq!(text.exit_code, 0, "{text:?}");
    for expected in [
        "Recorded on Decision:",
        "Supported by: GPT, DeepSeek",
        "Challenged by: Claude",
        "Repository verification: Codex",
        "Rejected alternative: Architecture A",
        "Primary objection: Migration cost",
        "Exchange: ? -> ?",
        "Support: ",
        "Objections: ",
        "Provenance gaps: proposal_event, outcome_event, source_reply",
    ] {
        assert!(text.stdout.contains(expected), "{expected}: {text:?}");
    }
    let view = why_json(&mut o, &legacy);
    assert_eq!(
        view["canonical_fields"]["supported_by"],
        json!(["GPT", "DeepSeek"])
    );
    assert_eq!(refs(&view["graph"]["nodes"]["proposal"]).len(), 1);
    assert_eq!(
        view["alternatives"],
        json!([format!("decision:{rejected}")])
    );

    let text = o.relay(&["why", &recovered]);
    assert_eq!(text.exit_code, 0, "{text:?}");
    assert!(
        text.stdout.contains("Proposal: Adopt architecture B."),
        "{text:?}"
    );
    let view = why_json(&mut o, &recovered);
    assert_eq!(view["exchange"]["reply_message_id"], json!(reply));
    assert_eq!(view["gaps"], json!(["reply_run"]));

    let text = o.relay(&["why", &rejected]);
    assert_eq!(text.exit_code, 0, "{text:?}");
    assert!(
        text.stdout.contains("Proposed by: not recorded"),
        "{text:?}"
    );
    why_json(&mut o, &rejected);
    o.finish();
}

/// Unknown and ambiguous ids, records contradicting their provenance and an
/// outdated ledger are refused on stderr with exit 1; nothing is written.
#[test]
fn why_refusals() {
    let Some(mut o) = Oracle::start("why_refusals", Slice::R7(1)) else {
        return;
    };
    let uninitialized = o.relay(&["why", "abc"]);
    assert_eq!(uninitialized.exit_code, 1, "{uninitialized:?}");
    assert!(
        uninitialized
            .stderr
            .contains("ERROR workspace not initialized"),
        "{uninitialized:?}"
    );
    o.write(
        "relay.yaml",
        "agents:\n  pl:\n    backend: api\n    adapter: openai_compatible\n    model: oracle-model\n    base_url: http://127.0.0.1:9/v1\nroles:\n  planner: pl\n  implementer: pl\n",
    );
    assert_eq!(o.relay(&["init"]).exit_code, 0);
    assert_eq!(o.relay(&["room", "create", "Design"]).exit_code, 0);
    let room = ids(&o, "rooms")[0].clone();
    for args in [
        vec!["why", "abc"],
        vec!["why", ""],
        vec!["why", "abc", "--json"],
    ] {
        let step = o.relay(&args);
        assert_eq!(step.exit_code, 1, "{step:?}");
        assert!(
            step.stderr
                .contains("ERROR decision ID is unknown or ambiguous"),
            "{step:?}"
        );
    }

    let task = "e5".repeat(16);
    let evidence = "f6".repeat(16);
    let in_room = format!(", '{room}'");
    let cases = [
        (
            "1a",
            "ghost",
            "accepted",
            ", room_id, references_json",
            format!("{in_room}, '[\"message:missing\"]'"),
        ),
        (
            "2b",
            "contradicted",
            "accepted",
            ", room_id",
            in_room.clone(),
        ),
        (
            "3c",
            "twice proposed",
            "proposed",
            ", room_id",
            in_room.clone(),
        ),
        ("4d", "orphaned", "superseded", ", room_id", in_room.clone()),
        // Task-scoped, citing evidence the store would never have accepted.
        (
            "5e",
            "forged proof",
            "accepted",
            ", task_id, references_json",
            format!(", '{task}', '[\"evidence:{evidence}\"]'"),
        ),
    ];
    let mut sql = format!(
        "INSERT INTO tasks (id, title, state, created_at, updated_at) VALUES ('{task}', 'scope', 'created', '{TS}', '{TS}');\
         INSERT INTO evidence_records (id, kind, task_id, produced_by, created_at) VALUES ('{evidence}', 'tests_passed', '{task}', 'relay:verification', '{TS}');"
    );
    for (prefix, statement, status, columns, values) in &cases {
        sql.push_str(&decision_row(
            &prefix.repeat(16),
            statement,
            status,
            columns,
            values,
        ));
    }
    sql.push_str(&event_row(
        &room,
        "decision_rejected",
        &[format!("decision:{}", "2b".repeat(16))],
    ));
    for _ in 0..2 {
        sql.push_str(&event_row(
            &room,
            "decision_proposed",
            &[format!("decision:{}", "3c".repeat(16))],
        ));
    }
    o.ledger_sql(&sql);

    let ambiguous = o.relay(&["why", ""]);
    assert_eq!(ambiguous.exit_code, 1, "{ambiguous:?}");
    for (prefix, expected) in [
        (
            "1a",
            "missing, foreign, or cyclic decision reference 'message:missing'",
        ),
        ("2b", "decision status contradicts outcome event"),
        ("3c", "multiple proposal events"),
        ("4d", "superseded decision has no successor"),
        ("5e", "invalid evidence provenance for 'evidence:"),
    ] {
        let step = o.relay(&["why", &prefix.repeat(16), "--json"]);
        assert_eq!(step.exit_code, 1, "{prefix}: {step:?}");
        assert!(step.stderr.contains(expected), "{expected}: {step:?}");
        assert!(step.stdout.is_empty(), "{step:?}");
    }

    o.ledger_sql("PRAGMA user_version = 8;");
    let outdated = o.relay(&["why", &"1a".repeat(16)]);
    assert_eq!(outdated.exit_code, 1, "{outdated:?}");
    assert!(
        outdated
            .stderr
            .contains("ERROR ledger schema v8 requires v9; migrate with a normal Relay command"),
        "{outdated:?}"
    );
    o.finish();
}
