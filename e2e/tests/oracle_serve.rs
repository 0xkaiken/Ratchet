//! The authenticated loopback server (SPEC §27 P9): `ratchet serve` exposes
//! one initialized workspace as `/v1/*` REST plus a replayable event
//! WebSocket. Every request needs `Authorization: Bearer <token>`; the bind
//! address must be a loopback address.

use ratchet_e2e::fake_openai::{FakeOpenAi, FakeResponse};
use ratchet_e2e::scripts::{codex_edit, codex_step, plan_step, review_pass};
use ratchet_e2e::{Oracle, Server, Slice, fake_runner_path, yaml_path};
use serde_json::{Value, json};

const TOKEN: &str = "oracle-server-token";

fn parse(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or_else(|err| panic!("{err}: {body}"))
}

fn get(o: &mut Oracle, server: &Server, path: &str) -> (u16, Value) {
    let response = o.http(server, "GET", path, Some(TOKEN), None);
    (response.status, parse(&response.body))
}

fn post(o: &mut Oracle, server: &Server, path: &str, body: &Value) -> (u16, Value) {
    let response = o.http(server, "POST", path, Some(TOKEN), Some(&body.to_string()));
    (response.status, parse(&response.body))
}

fn event_count(o: &Oracle) -> usize {
    o.ledger().count("event_log")
}

/// `ratchet serve` refuses a missing token, a non-loopback or non-address
/// host, an uninitialized workspace and an invalid configuration before it
/// binds anything.
#[test]
fn serve_refusals() {
    let Some(mut o) = Oracle::start("serve_refusals", Slice::R7(2)) else {
        return;
    };
    let refused = |o: &mut Oracle, args: &[&str], expected: &str| {
        let step = o.ratchet(args);
        assert_eq!(step.exit_code, 1, "{step:?}");
        assert!(step.stdout.contains(expected), "{expected}: {step:?}");
    };
    refused(&mut o, &["serve"], "ERROR RATCHET_SERVER_TOKEN must be set");
    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    refused(&mut o, &["serve"], "ERROR workspace is not initialized");
    refused(
        &mut o,
        &["serve", "--host", "0.0.0.0"],
        "ERROR server may bind only to a loopback address",
    );
    refused(
        &mut o,
        &["serve", "--host", "localhost"],
        "ERROR 'localhost' does not appear to be an IPv4 or IPv6 address",
    );
    o.set_env("RATCHET_SERVER_TOKEN", "");
    refused(&mut o, &["serve"], "ERROR RATCHET_SERVER_TOKEN must be set");
    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    o.write("ratchet.yaml", "agents: 5\n");
    refused(&mut o, &["serve"], "ERROR ");
    o.finish();
}

fn build_config(script: &std::path::Path) -> String {
    let exe = yaml_path(&fake_runner_path());
    format!(
        "agents:\n  codex:\n    backend: runner\n    adapter: codex_cli\n    runner:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      grant: workspace_write\n      timeout_seconds: 30\n  api:\n    backend: api\n    adapter: openai_compatible\n    model: oracle-model\n    base_url: http://127.0.0.1:9/v1\nroles:\n  planner: api\n  implementer: codex\nverification:\n  program: {exe}\n  args: ['--fake-check', 'hello.txt', 'hello']\n  timeout_seconds: 30\n",
        script = yaml_path(script),
    )
}

/// Every REST endpoint over a workspace with a gated build, a draft task
/// and a Room: authentication, success bodies, refusal codes and request
/// validation.
#[test]
fn serve_rest_endpoints() {
    let Some(mut o) = Oracle::start("serve_rest_endpoints", Slice::R7(2)) else {
        return;
    };
    let script = o.scratch("script.json");
    let steps = vec![
        plan_step(),
        codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
        review_pass(),
    ];
    std::fs::write(&script, json!({ "steps": steps }).to_string()).expect("write script");
    o.write(".gitignore", ".ratchet/\n");
    o.write("README.md", "# demo\n");
    o.write("ratchet.yaml", &build_config(&script));
    o.git_commit_all("initial");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    let build = o.ratchet(&["build", "Create hello.txt", "--agent", "codex"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    let gated = o.ledger().rows("tasks")[0]["id"]
        .as_str()
        .expect("task id")
        .to_owned();
    assert_eq!(o.ratchet(&["room", "create", "Design"]).exit_code, 0);

    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    let server = o.serve(&[]);

    // Authentication comes first, for every path.
    for (path, token) in [
        ("/v1/status", None),
        ("/v1/status", Some("wrong-token")),
        ("/v1/nowhere", None),
    ] {
        let response = o.http(&server, "GET", path, token, None);
        assert_eq!(response.status, 401, "{response:?}");
        assert_eq!(response.header("www-authenticate"), Some("Bearer"));
    }

    let (status, view) = get(&mut o, &server, "/v1/status");
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["tasks"].as_array().map(Vec::len), Some(1));
    let (status, agents) = get(&mut o, &server, "/v1/agents");
    assert_eq!(status, 200, "{agents}");
    assert_eq!(agents[0]["name"], "api");

    // Tasks.
    let (status, task) = post(
        &mut o,
        &server,
        "/v1/tasks",
        &json!({"title": "  Write docs  "}),
    );
    assert_eq!(status, 201, "{task}");
    assert_eq!(task["title"], "Write docs");
    let draft = task["id"].as_str().expect("task id").to_owned();
    let (status, refused) = post(&mut o, &server, "/v1/tasks", &json!({"title": "   "}));
    assert_eq!(status, 409, "{refused}");
    assert_eq!(refused["detail"]["code"], "invalid_input");
    for body in [json!({}), json!({"title": 5}), json!(["title"])] {
        let (status, invalid) = post(&mut o, &server, "/v1/tasks", &body);
        assert_eq!(status, 422, "{body}: {invalid}");
    }
    let malformed = o.http(
        &server,
        "POST",
        "/v1/tasks",
        Some(TOKEN),
        Some("{\"title\": "),
    );
    assert_eq!(malformed.status, 422, "{malformed:?}");

    // Approval.
    for (task, by, expected) in [
        (gated.as_str(), "bad id", 409),
        (gated.as_str(), "human:utku", 409),
        (draft.as_str(), "utku", 409),
        ("no-such-task", "utku", 404),
        ("", "utku", 404),
        (&gated[..8], "utku", 200),
        (gated.as_str(), "utku", 409),
    ] {
        let (status, body) = post(
            &mut o,
            &server,
            &format!("/v1/tasks/{task}/approve"),
            &json!({"by": by}),
        );
        assert_eq!(status, expected, "{task} {by}: {body}");
    }
    let (status, missing_by) = post(
        &mut o,
        &server,
        &format!("/v1/tasks/{draft}/approve"),
        &json!({}),
    );
    assert_eq!(status, 422, "{missing_by}");

    // Rooms.
    let (status, room) = get(&mut o, &server, "/v1/rooms/Design");
    assert_eq!(status, 200, "{room}");
    assert_eq!(room["room"]["name"], "Design");
    let (status, graph) = get(&mut o, &server, "/v1/rooms/design/graph");
    assert_eq!(status, 200, "{graph}");
    assert_eq!(graph["version"], "ratchet.room.graph.v1");
    for path in ["/v1/rooms/Nowhere", "/v1/rooms/Nowhere/graph"] {
        let (status, missing) = get(&mut o, &server, path);
        assert_eq!(status, 404, "{path}: {missing}");
        assert_eq!(missing["detail"]["code"], "not_found");
    }

    // Messages.
    let message = |extra: Value| {
        let mut body =
            json!({"by": "utku", "recipient": "@planner", "content": "Review the plan."});
        if let (Some(target), Some(fields)) = (body.as_object_mut(), extra.as_object()) {
            target.extend(fields.clone());
        }
        body
    };
    for (extra, expected) in [
        (json!({"room_id": "Design"}), 201),
        (
            json!({"room_id": "Design", "type": "clarification_request"}),
            201,
        ),
        (json!({"task_id": draft}), 201),
        (json!({}), 409),
        (json!({"by": "human:utku", "room_id": "Design"}), 409),
        (json!({"content": "  ", "room_id": "Design"}), 409),
        (json!({"room_id": "Design", "task_id": gated}), 409),
        (json!({"recipient": "@nobody", "room_id": "Design"}), 409),
        (json!({"room_id": "Nowhere"}), 404),
        (json!({"task_id": "no-such-task"}), 404),
        (json!({"room_id": "Design", "type": "bogus"}), 422),
        (json!({"room_id": 7}), 422),
    ] {
        let (status, body) = post(&mut o, &server, "/v1/messages", &message(extra.clone()));
        assert_eq!(status, expected, "{extra}: {body}");
    }

    // Events, routing and method errors.
    let total = event_count(&o);
    let (status, events) = get(&mut o, &server, "/v1/events");
    assert_eq!(status, 200, "{events}");
    assert_eq!(events.as_array().map(Vec::len), Some(total.min(100)));
    let (status, tail) = get(
        &mut o,
        &server,
        &format!("/v1/events?last_sequence={}", total - 2),
    );
    assert_eq!(status, 200, "{tail}");
    assert_eq!(tail.as_array().map(Vec::len), Some(2));
    for path in [
        "/v1/events?last_sequence=-1",
        "/v1/events?last_sequence=abc",
    ] {
        let (status, invalid) = get(&mut o, &server, path);
        assert_eq!(status, 422, "{path}: {invalid}");
    }
    let (status, unknown) = get(&mut o, &server, "/v1/nowhere");
    assert_eq!(status, 404, "{unknown}");
    let (status, method) = get(&mut o, &server, "/v1/tasks");
    assert_eq!(status, 405, "{method}");

    // The event stream: authenticated, replayable from any sequence, and
    // closed with 1003 when the client talks.
    for (path, token) in [
        ("/v1/events/ws", None),
        ("/v1/events/ws", Some("wrong-token")),
        ("/v1/events/ws?last_sequence=-1", Some(TOKEN)),
        ("/v1/events/ws?last_sequence=abc", Some(TOKEN)),
    ] {
        let refused = o.ws(&server, path, token, 0, None);
        assert_eq!(refused.status, 403, "{path}: {refused:?}");
    }
    let total = event_count(&o);
    let replay = o.ws(
        &server,
        &format!("/v1/events/ws?last_sequence={}", total - 3),
        Some(TOKEN),
        3,
        Some("hello"),
    );
    assert_eq!(replay.status, 101, "{replay:?}");
    assert_eq!(replay.frames.len(), 3, "{replay:?}");
    assert_eq!(replay.close_code, Some(1003), "{replay:?}");

    // The configuration loads once at startup; only the operations that
    // need it read it again.
    o.write(
        "ratchet.yaml",
        "agents: 5
",
    );
    let (status, _) = get(&mut o, &server, "/v1/status");
    assert_eq!(status, 200);
    let (status, _) = post(
        &mut o,
        &server,
        "/v1/tasks",
        &json!({"title": "Still fine"}),
    );
    assert_eq!(status, 201);
    let (status, refused) = post(
        &mut o,
        &server,
        "/v1/messages",
        &message(json!({"room_id": "Design"})),
    );
    assert_eq!(status, 409, "{refused}");
    assert_eq!(refused["detail"]["code"], "policy_refused");
    let (status, refused) = get(&mut o, &server, "/v1/agents");
    assert_eq!(status, 409, "{refused}");
    drop(server);
    o.finish();
}

/// A small custom protocol: two opinions, then a required synthesis.
const QUICK: &str = "name: quick
version: \"2\"
participants:
  - role: architect
    required_capabilities: [read_only_access]
  - role: critic
  - role: moderator
stages:
  - id: opinions
    participants: [architect, critic]
    edges:
      - {sender: architect, recipient: critic, types: [opinion]}
    allowed_message_types: [note, opinion]
    budgets: {max_agent_turns: 2, max_blocking_messages: 0}
    expected_outputs:
      - {role: architect, type: opinion}
      - {role: critic, type: opinion}
  - id: wrap
    participants: [moderator]
    edges: []
    allowed_message_types: [note, synthesis]
    budgets: {max_agent_turns: 1, max_blocking_messages: 0}
    expected_outputs:
      - {role: moderator, type: synthesis}
    completion: {require_synthesis: true}
completion: {require_synthesis: true}
";

fn api_agent(name: &str, base_url: &str) -> String {
    format!(
        "  {name}:\n    backend: api\n    adapter: openai_compatible\n    model: oracle-model\n    base_url: {base_url}\n"
    )
}

/// `POST /v1/discussions` runs a protocol to completion in a fresh Room;
/// the event stream then replays everything from the start.
#[test]
fn serve_discussion_and_event_stream() {
    let Some(mut o) = Oracle::start("serve_discussion_and_event_stream", Slice::R7(2)) else {
        return;
    };
    let fake = FakeOpenAi::start(vec![
        FakeResponse::completion("Critic: caching adds a failure mode.", 10, 5),
        FakeResponse::completion("Synthesis: adopt Redis behind a flag.", 10, 5),
    ]);
    o.placeholder(&fake.port().to_string(), "<port>");
    o.set_env("OPENAI_API_KEY", "sk-oracle-test-key");
    let base_url = fake.base_url();
    o.write(
        "ratchet.yaml",
        &format!(
            "agents:\n  hx:\n    backend: runner\n    adapter: codex_cli\n    model: oracle-model\n    runner:\n      executable_path: {exe}\n      timeout_seconds: 30\n{crit}{mod_}roles:\n  architect: hx\n  critic: crit\n  moderator: mod\n",
            exe = yaml_path(&fake_runner_path()),
            crit = api_agent("crit", &base_url),
            mod_ = api_agent("mod", &base_url),
        ),
    );
    o.write("protocols/quick.yaml", QUICK);
    o.write(
        ".fake-runner.json",
        &json!({"steps": [codex_step("Architect: a read-through cache fits.")]}).to_string(),
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    let server = o.serve(&["--host", "127.0.0.1"]);

    for (body, code) in [
        (json!({"topic": "   "}), "invalid_input"),
        (
            json!({"topic": "Cache?", "protocol": "../outside.yaml"}),
            "invalid_input",
        ),
        (
            json!({"topic": "Cache?", "protocol": "protocols/none.yaml"}),
            "invalid_input",
        ),
        // The bundled debate needs a repository_expert seat.
        (json!({"topic": "Cache?"}), "invalid_input"),
    ] {
        let (status, refused) = post(&mut o, &server, "/v1/discussions", &body);
        assert_eq!(status, 409, "{body}: {refused}");
        assert_eq!(refused["detail"]["code"], code, "{body}: {refused}");
    }
    let (status, missing) = post(&mut o, &server, "/v1/discussions", &json!({}));
    assert_eq!(status, 422, "{missing}");

    let (status, view) = post(
        &mut o,
        &server,
        "/v1/discussions",
        &json!({"topic": "Önbellek için Redis mi?", "protocol": "protocols/quick.yaml"}),
    );
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["protocol"], json!({"name": "quick", "version": "2"}));

    let total = event_count(&o);
    let stream = o.ws(&server, "/v1/events/ws", Some(TOKEN), total, None);
    assert_eq!(stream.status, 101, "{stream:?}");
    assert_eq!(stream.frames.len(), total, "{stream:?}");
    drop(server);
    o.attach("openai_requests", fake.finish());
    o.finish();
}

fn runner(name: &str, script: &std::path::Path, grant: &str) -> String {
    format!(
        "  {name}:\n    backend: runner\n    adapter: codex_cli\n    runner:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      grant: {grant}\n      timeout_seconds: 30\n",
        exe = yaml_path(&fake_runner_path()),
        script = yaml_path(script),
    )
}

/// A Room's feed and canonical graph over REST once it holds a frozen plan
/// and a superseded decision.
#[test]
fn serve_room_records() {
    let Some(mut o) = Oracle::start("serve_room_records", Slice::R7(2)) else {
        return;
    };
    let plan = "## Goal\nGreet.\n## Steps\n1. Write hello.txt\n## Files\nhello.txt\n## Verification\nhello.txt contains hello";
    let script = o.scratch("script.json");
    let write_steps = |steps: Vec<Value>| {
        std::fs::write(&script, json!({ "steps": steps }).to_string()).expect("write script");
        let _ = std::fs::remove_file(format!("{}.count", script.display()));
    };
    write_steps(vec![codex_step(plan)]);
    o.write(".gitignore", ".ratchet/\n");
    o.write("README.md", "# demo\n");
    o.write(
        "ratchet.yaml",
        &format!(
            "agents:\n{}{}roles:\n  planner: pl\n  implementer: codex\n",
            runner("pl", &script, "read_only"),
            runner("codex", &script, "workspace_write"),
        ),
    );
    o.git_commit_all("initial");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    assert_eq!(o.ratchet(&["room", "create", "Build Room"]).exit_code, 0);
    let ask = [
        "room",
        "ask",
        "@planner",
        "Plan the greeting.",
        "--by",
        "utku",
    ];
    assert_eq!(o.ratchet(&ask).exit_code, 0);
    let reply = o
        .ledger()
        .rows("messages")
        .iter()
        .find(|m| m["sender"] == "pl")
        .and_then(|m| m["id"].as_str().map(str::to_owned))
        .expect("plan reply");
    let freeze = [
        "room",
        "freeze",
        "Build Room",
        "--by",
        "utku",
        "--from-message",
        &reply,
    ];
    assert_eq!(o.ratchet(&freeze).exit_code, 0);
    let decide = |o: &mut Oracle, payload: Value| {
        std::fs::write(
            o.scratch("script.json"),
            json!({ "steps": [codex_step(&payload.to_string())] }).to_string(),
        )
        .expect("write script");
        let _ = std::fs::remove_file(format!("{}.count", o.scratch("script.json").display()));
        let step = o.ratchet(&["room", "decide", "@planner", "Decide?", "--by", "utku"]);
        assert_eq!(step.exit_code, 0, "{step:?}");
        o.ledger()
            .rows("decisions")
            .last()
            .and_then(|d| d["id"].as_str().map(str::to_owned))
            .expect("decision")
    };
    let first = decide(
        &mut o,
        json!({"schema_version": "ratchet.room_decision.v1", "outcome": "accept", "statement": "Keep it short.", "rationale": "Brevity."}),
    );
    decide(
        &mut o,
        json!({"schema_version": "ratchet.room_decision.v1", "outcome": "accept", "statement": "Short but polite.", "supersedes_decision_id": first}),
    );

    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    let server = o.serve(&[]);
    let (status, room) = get(&mut o, &server, "/v1/rooms/Build%20Room");
    assert_eq!(status, 200, "{room}");
    assert!(
        room["feed"].as_array().is_some_and(|f| f.len() > 5),
        "{room}"
    );
    let (status, graph) = get(&mut o, &server, "/v1/rooms/build%20room/graph");
    assert_eq!(status, 200, "{graph}");
    assert_eq!(graph["plans"][0]["nodes"].as_array().map(Vec::len), Some(1));
    assert_eq!(graph["decisions"].as_array().map(Vec::len), Some(2));
    drop(server);
    o.finish();
}
