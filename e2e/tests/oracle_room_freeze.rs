//! The human plan freeze (SPEC §27 P7.3; App. D.3): `relay room freeze`
//! adopts a planner's Room discussion reply as the canonical plan of a new
//! Room-bound task at IMPLEMENTING; `relay continue` then implements it with
//! no plan-stage run, and a Room-bound task's review findings become
//! canonical Room records.

use std::path::{Path, PathBuf};

use relay_e2e::scripts::{codex_edit, codex_step, review_findings, review_pass};
use relay_e2e::{Oracle, Slice, fake_harness_path, yaml_path};
use serde_json::{Value, json};

const PLAN: &str = "## Goal\nGreet.\n## Steps\n1. Write hello.txt\n## Files\nhello.txt\n## Verification\nhello.txt contains hello";
const REVISED: &str = "## Goal\nGreet politely.\n## Steps\n1. Write hello.txt with please\n## Files\nhello.txt\n## Verification\nhello.txt contains hello";

fn harness(name: &str, script: &Path, grant: &str) -> String {
    format!(
        "  {name}:\n    backend: harness\n    adapter: codex_cli\n    harness:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      grant: {grant}\n      timeout_seconds: 30\n",
        exe = yaml_path(&fake_harness_path()),
        script = yaml_path(script),
    )
}

fn config(script: &Path, implementer_grant: &str) -> String {
    format!(
        "agents:\n{}{}  api:\n    backend: api\n    adapter: openai_compatible\n    model: oracle-model\n    base_url: http://127.0.0.1:9/v1\nroles:\n  planner: pl\n  implementer: codex\nverification:\n  program: {exe}\n  args: ['--fake-check', 'hello.txt', 'hello']\n  timeout_seconds: 30\n",
        harness("pl", script, "read_only"),
        harness("codex", script, implementer_grant),
        exe = yaml_path(&fake_harness_path()),
    )
}

fn write_script(o: &Oracle, steps: Vec<Value>) -> PathBuf {
    let path = o.scratch("script.json");
    std::fs::write(&path, json!({ "steps": steps }).to_string()).expect("write script");
    path
}

fn prepared(o: &mut Oracle, steps: Vec<Value>) -> PathBuf {
    let script = write_script(o, steps);
    o.write(".gitignore", ".relay/\n");
    o.write("README.md", "# demo\n");
    o.write("relay.yaml", &config(&script, "workspace_write"));
    o.git_commit_all("initial");
    assert_eq!(o.relay(&["init"]).exit_code, 0);
    assert_eq!(o.relay(&["room", "create", "Build Room"]).exit_code, 0);
    script
}

fn last_message(o: &Oracle, sender: &str) -> String {
    o.ledger()
        .rows("messages")
        .iter()
        .rev()
        .find(|m| m["sender"] == sender)
        .and_then(|m| m["id"].as_str().map(str::to_owned))
        .expect("message")
}

fn row_ids(o: &Oracle, table: &str, column: &str, value: &str) -> Vec<String> {
    o.ledger()
        .rows(table)
        .iter()
        .filter(|row| row[column] == value)
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect()
}

fn freeze<'a>(source: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec![
        "room",
        "freeze",
        "Build Room",
        "--by",
        "utku",
        "--from-message",
        source,
    ];
    args.extend_from_slice(extra);
    args
}

fn ask(question: &str) -> Vec<&str> {
    vec!["room", "ask", "@planner", question, "--by", "utku"]
}

#[test]
fn room_freeze_binds_execution() {
    let Some(mut o) = Oracle::start("room_freeze_binds_execution", Slice::R6(4)) else {
        return;
    };
    let script = prepared(
        &mut o,
        vec![
            codex_step(PLAN),
            codex_step(REVISED),
            codex_edit("Wrote hello.", &[("hello.txt", "hello\n")]),
            review_findings(),
            codex_edit("Added please.", &[("hello.txt", "hello, please\n")]),
            review_pass(),
            codex_step("The task is implemented and reviewed."),
        ],
    );

    assert_eq!(o.relay(&ask("Plan the greeting.")).exit_code, 0);
    let plan_reply = last_message(&o, "pl");
    let request = last_message(&o, "human:utku");
    assert_eq!(o.relay(&ask("Make it polite.")).exit_code, 0);
    let revised_reply = last_message(&o, "pl");

    for (source, extra, expected) in [
        ("nope", vec![], "message 'nope' does not exist"),
        (
            request.as_str(),
            vec![],
            "the freeze source must be a canonical reply to a Room request",
        ),
        (
            plan_reply.as_str(),
            vec!["--title", "   "],
            "the freeze title must not be blank",
        ),
        (
            plan_reply.as_str(),
            vec!["--supersedes", "missing-plan"],
            "plan 'missing-plan' does not exist",
        ),
    ] {
        let refused = o.relay(&freeze(source, &extra));
        assert_eq!(refused.exit_code, 1, "{refused:?}");
        assert!(refused.stdout.contains(expected), "{expected}: {refused:?}");
    }
    let bad_by = o.relay(&[
        "room",
        "freeze",
        "Build Room",
        "--by",
        "a b",
        "--from-message",
        &plan_reply,
    ]);
    assert_eq!(bad_by.exit_code, 1, "{bad_by:?}");

    // The freeze binds execution: a read-only implementer is refused.
    o.write("relay.yaml", &config(&script, "read_only"));
    let read_only = o.relay(&freeze(&plan_reply, &[]));
    assert_eq!(read_only.exit_code, 1, "{read_only:?}");
    assert!(
        read_only.stdout.contains("cannot implement changes"),
        "{read_only:?}"
    );
    o.write("relay.yaml", &config(&script, "workspace_write"));

    let frozen = o.relay(&freeze(&plan_reply, &["--title", "Greet task"]));
    assert_eq!(frozen.exit_code, 0, "{frozen:?}");
    assert!(
        frozen.stdout.contains("[implementing] - Greet task"),
        "{frozen:?}"
    );
    assert!(frozen.stdout.contains("Implementer codex"), "{frozen:?}");
    let again = o.relay(&freeze(&plan_reply, &[]));
    assert_eq!(again.exit_code, 1, "{again:?}");
    assert!(again.stdout.contains("is already frozen"), "{again:?}");

    // A superseding freeze at the quiescent tip moves the canonical plan.
    let first_plan = row_ids(&o, "artifacts", "kind", "plan")[0].clone();
    let superseding = o.relay(&freeze(&revised_reply, &["--supersedes", &first_plan]));
    assert_eq!(superseding.exit_code, 0, "{superseding:?}");
    assert!(
        superseding
            .stdout
            .contains(&format!("Supersedes {first_plan}")),
        "{superseding:?}"
    );
    let stale = o.relay(&freeze(&plan_reply, &["--supersedes", &first_plan]));
    assert_eq!(stale.exit_code, 1, "{stale:?}");

    let task = row_ids(&o, "tasks", "state", "implementing")[0].clone();
    assert_eq!(o.relay(&["status"]).exit_code, 0);
    let built = o.relay(&["continue", &task]);
    assert_eq!(built.exit_code, 0, "{built:?}");
    assert_eq!(o.ledger().count("findings"), 1, "{built:?}");

    // The planner's context now carries the task, its plan chain, evidence
    // and artifacts; the feed renders the freeze and the finding.
    assert_eq!(o.relay(&ask("Status?")).exit_code, 0);
    let feed = o.relay(&["room", "resume", "Build Room"]);
    assert_eq!(feed.exit_code, 0, "{feed:?}");
    for expected in [
        "plan_frozen relay:rooms: plan frozen:",
        "finding relay:rooms: medium: Missing please",
    ] {
        assert!(feed.stdout.contains(expected), "{expected}: {feed:?}");
    }
    assert_eq!(o.relay_exact(&["inspect", &task, "--json"]).exit_code, 0);
    assert_eq!(o.relay(&["approve", &task, "--by", "utku"]).exit_code, 0);
    o.capture_files(&["hello.txt"]);
    o.finish();
}

fn signal(kind: &str, to_role: &str, body: &str) -> String {
    json!({
        "schema_version": "relay.stage_signal.v1",
        "kind": kind,
        "to_role": to_role,
        "body": body,
        "references": []
    })
    .to_string()
}

/// A Room-bound task's micro-exchanges route through the Room's seats and
/// its OPEN fence: a closed Room parks the build with a `room_closed`
/// escalation, and a plan-superseding planner decision becomes the Room's
/// canonical revised plan.
#[test]
fn room_task_signals_and_plan_revision() {
    let Some(mut o) = Oracle::start("room_task_signals_and_plan_revision", Slice::R6(4)) else {
        return;
    };
    let decision = json!({
        "schema_version": "relay.planner_decision.v1",
        "outcome": "accept",
        "plan_effect": "supersede",
        "statement": "Greet politely.",
        "rationale": "The reviewer is right.",
        "revised_plan": REVISED,
        "references": []
    });
    prepared(
        &mut o,
        vec![
            codex_step(PLAN),
            codex_edit("Wrote hello.", &[("hello.txt", "hello\n")]),
            codex_step(&signal(
                "challenge",
                "planner",
                "The plan never asks for politeness.",
            )),
            codex_step(&decision.to_string()),
            review_pass(),
            codex_step("Revised and reviewed."),
        ],
    );
    assert_eq!(o.relay(&ask("Plan the greeting.")).exit_code, 0);
    let reply = last_message(&o, "pl");
    assert_eq!(o.relay(&freeze(&reply, &[])).exit_code, 0);
    let task = row_ids(&o, "tasks", "state", "implementing")[0].clone();

    // The Room's OPEN fence refuses the review's challenge: the task parks.
    assert_eq!(o.relay(&["room", "close", "Build Room"]).exit_code, 0);
    let parked = o.relay(&["continue", &task]);
    assert!(
        o.ledger().rows("artifacts").iter().any(|a| a["content"]
            .as_str()
            .is_some_and(|c| c.contains("\"room_closed\""))),
        "{parked:?}"
    );

    // Resumed, the planner answers through its Room seat and supersedes the
    // plan; the continued review passes against the revised plan.
    assert_eq!(o.relay(&["room", "resume", "Build Room"]).exit_code, 0);
    let resumed = o.relay(&["continue", &task]);
    assert_eq!(resumed.exit_code, 0, "{resumed:?}");
    let kinds: Vec<String> = o
        .ledger()
        .rows("event_log")
        .iter()
        .filter_map(|e| e["type"].as_str().map(str::to_owned))
        .collect();
    assert!(kinds.contains(&"room_plan_revised".to_owned()));
    assert_eq!(o.relay(&ask("Where are we?")).exit_code, 0);
    let feed = o.relay(&["room", "resume", "Build Room"]);
    assert!(feed.stdout.contains("plan_revised"), "{feed:?}");
    assert_eq!(o.relay(&["status"]).exit_code, 0);
    o.finish();
}

fn decision_reply(statement: &str, extra: &Value) -> Value {
    let mut payload = json!({
        "schema_version": "relay.room_decision.v1",
        "outcome": "accept",
        "statement": statement,
    });
    if let (Some(target), Some(fields)) = (payload.as_object_mut(), extra.as_object()) {
        target.extend(fields.clone());
    }
    codex_step(&payload.to_string())
}

/// `relay room graph` reconstructs the canonical plan chains, decisions
/// and findings of one Room, as text or the `relay.room.graph.v1` envelope.
#[test]
fn room_graph_renders_canonical_records() {
    let Some(mut o) = Oracle::start("room_graph_renders_canonical_records", Slice::R6(5)) else {
        return;
    };
    let script = prepared(&mut o, vec![codex_step(PLAN), codex_step(REVISED)]);
    let empty = o.relay(&["room", "graph", "Build Room"]);
    assert_eq!(empty.exit_code, 0, "{empty:?}");
    let empty_json = o.relay_exact(&["room", "graph", "Build Room", "--json"]);
    assert_eq!(empty_json.exit_code, 0, "{empty_json:?}");
    let missing = o.relay(&["room", "graph", "Nowhere"]);
    assert_eq!(missing.exit_code, 1, "{missing:?}");

    assert_eq!(o.relay(&ask("Plan the greeting.")).exit_code, 0);
    let plan_reply = last_message(&o, "pl");
    assert_eq!(o.relay(&ask("Make it polite.")).exit_code, 0);
    let revised_reply = last_message(&o, "pl");
    assert_eq!(o.relay(&freeze(&plan_reply, &[])).exit_code, 0);
    let first_plan = row_ids(&o, "artifacts", "kind", "plan")[0].clone();
    assert_eq!(
        o.relay(&freeze(&revised_reply, &["--supersedes", &first_plan]))
            .exit_code,
        0
    );

    // Decisions: an accepted one citing the frozen plan, then its successor.
    let steps = vec![decision_reply(
        "Keep the greeting short.",
        &json!({"references": [format!("plan:{first_plan}")]}),
    )];
    std::fs::write(&script, json!({"steps": steps}).to_string()).expect("rewrite script");
    let _ = std::fs::remove_file(format!("{}.count", script.display()));
    assert_eq!(
        o.relay(&["room", "decide", "@planner", "Short?", "--by", "utku"])
            .exit_code,
        0
    );
    let first_decision = o.ledger().rows("decisions")[0]["id"]
        .as_str()
        .expect("decision id")
        .to_owned();
    let steps = vec![decision_reply(
        "Keep it short but polite.",
        &json!({"supersedes_decision_id": first_decision}),
    )];
    std::fs::write(&script, json!({"steps": steps}).to_string()).expect("rewrite script");
    let _ = std::fs::remove_file(format!("{}.count", script.display()));
    assert_eq!(
        o.relay(&["room", "decide", "@planner", "Polite?", "--by", "utku"])
            .exit_code,
        0
    );

    let text = o.relay(&["room", "graph", "Build Room"]);
    assert_eq!(text.exit_code, 0, "{text:?}");
    assert!(text.stdout.contains("Plan chain (task"), "{text:?}");
    assert!(text.stdout.contains("frozen by human:utku"), "{text:?}");
    assert!(text.stdout.contains("superseded_by="), "{text:?}");
    let json_view = o.relay_exact(&["room", "graph", "Build Room", "--json"]);
    assert_eq!(json_view.exit_code, 0, "{json_view:?}");
    let view: Value = serde_json::from_str(json_view.stdout.trim()).expect("graph json");
    assert_eq!(view["version"], "relay.room.graph.v1");
    assert_eq!(view["plans"][0]["nodes"].as_array().map(Vec::len), Some(2));
    assert_eq!(view["decisions"].as_array().map(Vec::len), Some(2));
    o.finish();
}

/// Known divergence (plan §12): review artifacts are task-scoped, so the
/// reference's finding source check (`room_id == finding.room_id`) rejects
/// every real Room finding and `room graph` refuses the Room. The native
/// build binds the review artifact through its Room-bound task instead.
#[test]
fn cross_room_graph_lists_review_findings() {
    let Some(mut o) = Oracle::cross("cross_room_graph_lists_review_findings", Slice::R6(5)) else {
        return;
    };
    prepared(
        &mut o,
        vec![
            codex_step(PLAN),
            codex_edit("Wrote hello.", &[("hello.txt", "hello\n")]),
            review_findings(),
            codex_edit("Added please.", &[("hello.txt", "hello, please\n")]),
            review_pass(),
        ],
    );
    assert_eq!(o.relay(&ask("Plan the greeting.")).exit_code, 0);
    let reply = last_message(&o, "pl");
    assert_eq!(o.relay(&freeze(&reply, &[])).exit_code, 0);
    let task = row_ids(&o, "tasks", "state", "implementing")[0].clone();
    assert_eq!(o.relay(&["continue", &task]).exit_code, 0);
    assert_eq!(o.ledger().count("findings"), 1);

    let native = o.relay(&["room", "graph", "Build Room"]);
    assert_eq!(native.exit_code, 0, "{native:?}");
    assert!(native.stdout.contains("Finding "), "{native:?}");
    let reference = o.reference(&["room", "graph", "Build Room"]);
    assert_eq!(reference.exit_code, 1, "{reference:?}");
    assert!(
        reference.stdout.contains("names a foreign review artifact"),
        "{reference:?}"
    );
}
