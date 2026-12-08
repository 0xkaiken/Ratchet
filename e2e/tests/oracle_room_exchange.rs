//! Targeted Room exchanges (SPEC §27 P7.2/P7.4): `ratchet room ask` sends a
//! human question to one persisted seat and saves the canonical
//! request/reply pair. The seat receives a participant context rebuilt from
//! canonical Room records; a runner seat that persists its session handle
//! resumes it, and a handle the runner rejects falls back once to a fresh
//! run.

use std::path::Path;

use ratchet_e2e::fake_openai::{FakeOpenAi, FakeResponse};
use ratchet_e2e::{Oracle, Slice, fake_runner_path, yaml_path};
use serde_json::{Value, json};

const TEST_KEY: &str = "sk-oracle-test-key";
const SESSION_1: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
const SESSION_2: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";

fn api_agent(name: &str, base_url: &str) -> String {
    format!(
        "  {name}:\n    backend: api\n    adapter: openai_compatible\n    model: oracle-model\n    base_url: {base_url}\n"
    )
}

fn start(name: &str, responses: Vec<FakeResponse>) -> Option<(Oracle, FakeOpenAi)> {
    let mut o = Oracle::start(name, Slice::R6(2))?;
    let server = FakeOpenAi::start(responses);
    o.placeholder(&server.port().to_string(), "<port>");
    o.set_env("OPENAI_API_KEY", TEST_KEY);
    Some((o, server))
}

fn ask<'a>(question: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["room", "ask", "@planner", question, "--by", "utku"];
    args.extend_from_slice(extra);
    args
}

#[test]
fn room_ask_api_seat_and_refusals() {
    let Some((mut o, server)) = start(
        "room_ask_api_seat_and_refusals",
        vec![
            FakeResponse::completion("Start with the cache layer.", 10, 5),
            FakeResponse::completion("Then measure hit rates.", 12, 6),
            FakeResponse::error(500, r#"{"error": {"message": "upstream down"}}"#),
        ],
    ) else {
        return;
    };
    let base_url = server.base_url();
    let config = |extra: &str| {
        format!(
            "agents:\n{}{}{extra}roles:\n  planner: pl\n  implementer: codex\n",
            api_agent("pl", &base_url),
            api_agent("codex", &base_url),
        )
    };
    o.write("ratchet.yaml", &config(&api_agent("rev", &base_url)));
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let no_room = o.ratchet(&ask("What first?", &[]));
    assert_eq!(no_room.exit_code, 1, "{no_room:?}");
    assert!(no_room.stdout.contains("no active Room"), "{no_room:?}");

    assert_eq!(o.ratchet(&["room", "create", "Design"]).exit_code, 0);
    let first = o.ratchet(&ask("What first?", &[]));
    assert_eq!(first.exit_code, 0, "{first:?}");
    assert!(first.stdout.contains("Seat @planner -> pl"), "{first:?}");
    assert!(
        first.stdout.contains("human:utku: What first?"),
        "{first:?}"
    );
    assert!(
        first.stdout.contains("pl: Start with the cache layer."),
        "{first:?}"
    );
    // The second ask sees the first exchange in its reconstructed context.
    let second = o.ratchet(&ask("And then?", &["--room", "design"]));
    assert_eq!(second.exit_code, 0, "{second:?}");

    for (args, expected) in [
        (
            vec!["room", "ask", "@planner", "x", "--by", "bad id"],
            "--by must be a non-empty",
        ),
        (
            vec!["room", "ask", "planner", "x", "--by", "utku"],
            "target must be one Room role in @role form",
        ),
        (
            vec!["room", "ask", "@a@b", "x", "--by", "utku"],
            "target must be one Room role in @role form",
        ),
        (
            vec!["room", "ask", "@reviewer", "x", "--by", "utku"],
            "Room 'Design' has no @reviewer seat",
        ),
        (
            vec![
                "room", "ask", "@planner", "x", "--by", "utku", "--room", "Nowhere",
            ],
            "does not exist in this workspace",
        ),
    ] {
        let refused = o.ratchet(&args);
        assert_eq!(refused.exit_code, 1, "{refused:?}");
        assert!(refused.stdout.contains(expected), "{expected}: {refused:?}");
    }

    // A seat whose agent left the configuration is refused before sending.
    assert_eq!(
        o.ratchet(&["room", "bind", "Design", "reviewer", "rev"])
            .exit_code,
        0
    );
    o.write("ratchet.yaml", &config(""));
    let unknown = o.ratchet(&["room", "ask", "@reviewer", "x", "--by", "utku"]);
    assert_eq!(unknown.exit_code, 1, "{unknown:?}");
    assert!(
        unknown
            .stdout
            .contains("Room seat @reviewer references unknown agent 'rev'"),
        "{unknown:?}"
    );

    // A failed delivery leaves the request without a reply.
    let failed = o.ratchet(&ask("Still there?", &[]));
    assert_eq!(failed.exit_code, 1, "{failed:?}");
    assert!(
        failed.stdout.contains("ERROR incomplete Room exchange:"),
        "{failed:?}"
    );

    // A closed Room refuses the exchange before anything is sent.
    assert_eq!(o.ratchet(&["room", "close", "Design"]).exit_code, 0);
    let closed = o.ratchet(&ask("Hello?", &["--room", "Design"]));
    assert_eq!(closed.exit_code, 1, "{closed:?}");
    assert!(
        closed
            .stdout
            .contains("ERROR Room exchange refused: room 'Design' is closed"),
        "{closed:?}"
    );
    assert_eq!(o.ratchet(&["room", "resume", "Design"]).exit_code, 0);

    let requests = server.finish();
    assert_eq!(requests.as_array().map(Vec::len), Some(3));
    o.attach("openai_requests", requests);
    let ledger = o.ledger();
    assert_eq!(ledger.count("messages"), 5);
    o.finish();
}

fn claude_result(text: &str, session: &str, record: &Path) -> Value {
    json!({
        "record": record.to_string_lossy(),
        "stdout": [json!({
            "type": "result",
            "subtype": "success",
            "is_error": false,
            "result": text,
            "session_id": session,
            "usage": {"input_tokens": 12, "output_tokens": 4}
        }).to_string()],
    })
}

fn read_record(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).expect("read record")).expect("record json")
}

fn argv(record: &Value) -> Vec<String> {
    record["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

#[test]
fn room_ask_resumes_and_falls_back() {
    let Some(mut o) = Oracle::start("room_ask_resumes_and_falls_back", Slice::R6(2)) else {
        return;
    };
    let records: Vec<_> = (1..=4)
        .map(|i| o.scratch(&format!("record-{i}.json")))
        .collect();
    let script = o.scratch("script.json");
    let steps = json!({"steps": [
        claude_result("Plan: cache first.", SESSION_1, &records[0]),
        claude_result("Resumed: measure next.", SESSION_2, &records[1]),
        {
            "record": records[2].to_string_lossy(),
            "stderr": format!("Error: No conversation found with session ID: {SESSION_2}"),
            "exit_code": 1
        },
        claude_result("Fresh: measure next.", SESSION_1, &records[3]),
    ]});
    std::fs::write(&script, steps.to_string()).expect("write script");
    o.write(
        "ratchet.yaml",
        &format!(
            "agents:\n  pl:\n    backend: runner\n    adapter: claude_code\n    runner:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      timeout_seconds: 30\n      persist_session_ref: true\nroles:\n  planner: pl\n",
            exe = yaml_path(&fake_runner_path()),
            script = yaml_path(&script),
        ),
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    assert_eq!(o.ratchet(&["room", "create", "Design"]).exit_code, 0);

    let first = o.ratchet(&ask("What first?", &[]));
    assert_eq!(first.exit_code, 0, "{first:?}");
    assert!(!argv(&read_record(&records[0])).contains(&"--resume".to_owned()));

    let second = o.ratchet(&ask("What next?", &[]));
    assert_eq!(second.exit_code, 0, "{second:?}");
    let resumed = read_record(&records[1]);
    let resumed_argv = argv(&resumed);
    let at = resumed_argv
        .iter()
        .position(|a| a == "--resume")
        .expect("resume flag");
    assert_eq!(resumed_argv[at + 1], SESSION_1);
    assert!(
        resumed["stdin"]
            .as_str()
            .is_some_and(|s| s.contains(&format!("[ratchet:continuity resumed:{SESSION_1}]"))),
        "{resumed}"
    );

    // The runner rejects the newest handle: one fresh fallback run answers.
    let third = o.ratchet(&ask("Confirm?", &[]));
    assert_eq!(third.exit_code, 0, "{third:?}");
    assert!(
        third.stdout.contains("pl: Fresh: measure next."),
        "{third:?}"
    );
    assert!(argv(&read_record(&records[2])).contains(&"--resume".to_owned()));
    let fallback = read_record(&records[3]);
    assert!(!argv(&fallback).contains(&"--resume".to_owned()));
    assert!(
        fallback["stdin"]
            .as_str()
            .is_some_and(|s| s.contains("[ratchet:continuity resume-rejected]")),
        "{fallback}"
    );

    let ledger = o.ledger();
    let kinds: Vec<String> = ledger
        .rows("event_log")
        .iter()
        .filter_map(|e| e["type"].as_str().map(str::to_owned))
        .collect();
    assert!(kinds.contains(&"run_session_resume_rejected".to_owned()));
    assert!(kinds.contains(&"message_delivery_fallback".to_owned()));
    let records: Vec<Value> = records.iter().map(|path| read_record(path)).collect();
    o.attach("runner_records", json!(records));
    o.finish();
}

fn decision(outcome: &str, statement: &str, extra: &Value) -> FakeResponse {
    let mut payload = json!({
        "schema_version": "ratchet.room_decision.v1",
        "outcome": outcome,
        "statement": statement,
    });
    if let (Some(target), Some(fields)) = (payload.as_object_mut(), extra.as_object()) {
        target.extend(fields.clone());
    }
    FakeResponse::completion(&payload.to_string(), 20, 10)
}

fn decide<'a>(question: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["room", "decide", "@planner", question, "--by", "utku"];
    args.extend_from_slice(extra);
    args
}

fn ids(o: &Oracle, table: &str) -> Vec<String> {
    o.ledger()
        .rows(table)
        .iter()
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect()
}

/// `ratchet room decide` asks the planner seat for a strict
/// `ratchet.room_decision.v1` reply and promotes a valid one into a canonical
/// Room decision; anything else promotes nothing.
#[test]
fn room_decide_promotes_decisions() {
    let Some(mut o) = Oracle::start("room_decide_promotes_decisions", Slice::R6(3)) else {
        return;
    };
    o.set_env("OPENAI_API_KEY", TEST_KEY);
    let config = |base_url: &str| {
        format!(
            "agents:\n{}{}roles:\n  planner: pl\n  implementer: codex\n",
            api_agent("pl", base_url),
            api_agent("codex", base_url),
        )
    };
    let serve = |o: &mut Oracle, responses: Vec<FakeResponse>, label: &str| {
        let server = FakeOpenAi::start(responses);
        o.placeholder(&server.port().to_string(), label);
        o.write("ratchet.yaml", &config(&server.base_url()));
        server
    };

    let first = serve(
        &mut o,
        vec![FakeResponse::completion("Cache reads, not writes.", 10, 5)],
        "<port-1>",
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    assert_eq!(o.ratchet(&["room", "create", "Design"]).exit_code, 0);
    assert_eq!(o.ratchet(&ask("Where do we cache?", &[])).exit_code, 0);
    let asked = ids(&o, "messages")[0].clone();
    let wrong_seat = o.ratchet(&["room", "decide", "@implementer", "x", "--by", "utku"]);
    assert_eq!(wrong_seat.exit_code, 1, "{wrong_seat:?}");
    assert!(
        wrong_seat
            .stdout
            .contains("addresses the planner seat only"),
        "{wrong_seat:?}"
    );

    let second = serve(
        &mut o,
        vec![
            decision(
                "accept",
                "Adopt a read-through cache.",
                &json!({"rationale": "Reads dominate.", "references": [format!("message:{asked}")]}),
            ),
            FakeResponse::completion("I think we should cache.", 10, 5),
            decision("reject", "Shard the cache now.", &json!({})),
            decision(
                "accept",
                "Cite a ghost.",
                &json!({"references": ["message:does-not-exist"]}),
            ),
            decision(
                "reject",
                "Reject and supersede.",
                &json!({"supersedes_decision_id": "anything"}),
            ),
        ],
        "<port-2>",
    );
    let accepted = o.ratchet(&decide("Read-through or write-through?", &[]));
    assert_eq!(accepted.exit_code, 0, "{accepted:?}");
    assert!(
        accepted
            .stdout
            .contains("[accepted]: Adopt a read-through cache."),
        "{accepted:?}"
    );
    let first_decision = ids(&o, "decisions")[0].clone();
    for (question, outcome) in [
        ("Prose please?", 1),
        ("Shard now?", 0),
        ("Ghost?", 1),
        ("Both?", 1),
    ] {
        let step = o.ratchet(&decide(question, &["--room", "design"]));
        assert_eq!(step.exit_code, outcome, "{question}: {step:?}");
        if outcome == 1 {
            assert!(
                step.stdout.contains("ERROR no canonical decision promoted"),
                "{step:?}"
            );
        }
    }
    assert_eq!(o.ledger().count("decisions"), 2);

    let third = serve(
        &mut o,
        vec![
            decision(
                "accept",
                "Adopt a write-through cache.",
                &json!({"supersedes_decision_id": first_decision}),
            ),
            decision(
                "accept",
                "Supersede it again.",
                &json!({"supersedes_decision_id": first_decision}),
            ),
            FakeResponse::completion("Noted.", 10, 5),
        ],
        "<port-3>",
    );
    let superseding = o.ratchet(&decide("Switch to write-through?", &[]));
    assert_eq!(superseding.exit_code, 0, "{superseding:?}");
    let stale = o.ratchet(&decide("Again?", &[]));
    assert_eq!(stale.exit_code, 1, "{stale:?}");
    // The planner's next context lists the live accepted decisions.
    assert_eq!(o.ratchet(&ask("What did we decide?", &[])).exit_code, 0);
    let feed = o.ratchet(&["room", "resume", "Design"]);
    assert_eq!(feed.exit_code, 0, "{feed:?}");
    for expected in [
        "decision_accepted pl: accepted: Adopt a read-through cache.",
        "decision_rejected pl: rejected: Shard the cache now.",
        "decision_superseded ratchet:rooms: superseded by",
    ] {
        assert!(feed.stdout.contains(expected), "{expected}: {feed:?}");
    }

    let requests: Vec<Value> = [first, second, third]
        .into_iter()
        .map(FakeOpenAi::finish)
        .collect();
    o.attach("openai_requests", json!(requests));
    o.finish();
}
