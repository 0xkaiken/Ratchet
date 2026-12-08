//! The R8 endpoint additions (native-only, plan §5): the rest of
//! `ratchet-ops` on the wire for the desktop app. Reads and Room commands
//! answer synchronously; long-running operations answer `202` with an
//! operation id and finish in the background, observable at
//! `GET /v1/operations/{id}`.

use std::time::{Duration, Instant};

use ratchet_e2e::fake_openai::{FakeOpenAi, FakeResponse};
use ratchet_e2e::scripts::{codex_edit, plan_step, review_pass};
use ratchet_e2e::{Oracle, Server, Slice, fake_runner_path, yaml_path};
use serde_json::{Value, json};

const TOKEN: &str = "desktop-api-token";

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

/// Start a long-running operation and wait for it to settle; returns the
/// final operation document.
fn run_operation(o: &mut Oracle, server: &Server, kind: &str, body: &Value) -> Value {
    let (status, started) = post(o, server, &format!("/v1/operations/{kind}"), body);
    assert_eq!(status, 202, "{kind}: {started}");
    let id = started["operation_id"]
        .as_str()
        .expect("operation_id")
        .to_owned();
    let path = format!("/v1/operations/{id}");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        // Polls are not recorded: their count depends on timing.
        let response = ratchet_e2e::http::request(
            server.port,
            "GET",
            &path,
            Some(&format!("Bearer {TOKEN}")),
            None,
        );
        assert_eq!(response.status, 200, "{response:?}");
        let operation = parse(&response.body);
        if operation["status"] != "running" {
            let (_, settled) = get(o, server, &path);
            assert_eq!(settled["operation_id"], id.as_str());
            assert_eq!(settled["kind"], kind);
            return settled;
        }
        assert!(Instant::now() < deadline, "{kind} never settled");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn build_config(script: &std::path::Path) -> String {
    let exe = yaml_path(&fake_runner_path());
    format!(
        "agents:\n  codex:\n    backend: runner\n    adapter: codex_cli\n    runner:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      grant: workspace_write\n      timeout_seconds: 30\n  api:\n    backend: api\n    adapter: openai_compatible\n    model: oracle-model\n    base_url: http://127.0.0.1:9/v1\nroles:\n  planner: api\n  implementer: codex\nverification:\n  program: {exe}\n  args: ['--fake-check', 'hello.txt', 'hello']\n  timeout_seconds: 30\n",
        script = yaml_path(script),
    )
}

/// A build started over the wire, then the task, run and history reads,
/// `continue` refusals, and request validation.
#[test]
fn desktop_api_build_and_reads() {
    let Some(mut o) = Oracle::native("desktop_api_build_and_reads", Slice::R8(2)) else {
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
    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    let server = o.serve(&[]);

    // Validation and authentication happen before anything starts.
    let (status, missing) = post(&mut o, &server, "/v1/operations/build", &json!({}));
    assert_eq!(status, 422, "{missing}");
    let unauthorized = o.http(&server, "POST", "/v1/operations/build", None, Some("{}"));
    assert_eq!(unauthorized.status, 401, "{unauthorized:?}");

    let build = run_operation(
        &mut o,
        &server,
        "build",
        &json!({"prompt": "Create hello.txt", "agent": "codex"}),
    );
    assert_eq!(build["status"], "succeeded", "{build}");
    assert_eq!(build["error"], Value::Null);
    let report = &build["result"];
    assert_eq!(report["view"]["pending_approval"], true, "{report}");
    let task_id = report["view"]["task"]["id"]
        .as_str()
        .expect("task id")
        .to_owned();
    let run_id = report["run"]["run_id"].as_str().expect("run id").to_owned();

    // Reads.
    let (status, ledger) = get(&mut o, &server, &format!("/v1/tasks/{task_id}"));
    assert_eq!(status, 200, "{ledger}");
    assert_eq!(ledger["task"]["id"], task_id.as_str());
    let (status, by_prefix) = get(&mut o, &server, &format!("/v1/tasks/{}", &task_id[..8]));
    assert_eq!(status, 200, "{by_prefix}");
    assert_eq!(by_prefix, ledger);
    let (status, unknown) = get(&mut o, &server, "/v1/tasks/ffffffff");
    assert_eq!(status, 404, "{unknown}");
    assert_eq!(unknown["detail"]["code"], "not_found");

    let (status, history) = get(&mut o, &server, "/v1/history");
    assert_eq!(status, 200, "{history}");
    let all = history.as_array().expect("history").len();
    assert!(all >= 2, "{history}");
    let (status, one) = get(&mut o, &server, "/v1/history?limit=1");
    assert_eq!(status, 200, "{one}");
    assert_eq!(one.as_array().map(Vec::len), Some(1));
    for bad in ["0", "-1", "x", "1.5"] {
        let (status, refused) = get(&mut o, &server, &format!("/v1/history?limit={bad}"));
        assert_eq!(status, 422, "limit={bad}: {refused}");
    }

    let (status, detail) = get(&mut o, &server, &format!("/v1/runs/{run_id}"));
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["run"]["id"], run_id.as_str());
    assert!(detail["artifacts"].is_array() && detail["events"].is_array());
    let (status, unknown) = get(&mut o, &server, "/v1/runs/ffffffff");
    assert_eq!(status, 404, "{unknown}");

    // `continue` refuses an unknown task before starting, and a gated task
    // as a failed operation.
    let (status, unknown) = post(
        &mut o,
        &server,
        "/v1/operations/continue",
        &json!({"task_id": "ffffffff"}),
    );
    assert_eq!(status, 404, "{unknown}");
    let (status, bad) = post(
        &mut o,
        &server,
        "/v1/operations/continue",
        &json!({"settle_interrupted": "yes"}),
    );
    assert_eq!(status, 422, "{bad}");
    let parked = run_operation(
        &mut o,
        &server,
        "continue",
        &json!({"task_id": task_id, "settle_interrupted": false}),
    );
    assert_eq!(parked["status"], "failed", "{parked}");
    assert!(parked["error"]["code"].is_string(), "{parked}");
    assert_eq!(parked["result"], Value::Null);

    // The operation registry.
    let (status, listed) = get(&mut o, &server, "/v1/operations");
    assert_eq!(status, 200, "{listed}");
    let kinds: Vec<&str> = listed
        .as_array()
        .expect("operations")
        .iter()
        .filter_map(|op| op["kind"].as_str())
        .collect();
    assert_eq!(kinds, ["build", "continue"], "{listed}");
    let (status, unknown) = get(&mut o, &server, "/v1/operations/ffffffff");
    assert_eq!(status, 404, "{unknown}");
    drop(server);
    o.finish();
}

const SOLO: &str = "name: solo
version: \"1\"
participants:
  - role: architect
  - role: moderator
stages:
  - id: opinions
    participants: [architect]
    edges: []
    allowed_message_types: [note, opinion]
    budgets: {max_agent_turns: 1, max_blocking_messages: 0}
    expected_outputs:
      - {role: architect, type: opinion}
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

#[test]
fn desktop_room_surfaces_claude_quota_error_on_nonzero_exit() {
    let Some(mut o) = Oracle::native("desktop_room_claude_quota_error", Slice::R8(6)) else {
        return;
    };
    let script = o.scratch("claude-quota.json");
    let result = json!({
        "type": "result",
        "subtype": "success",
        "is_error": true,
        "result": "You've hit your 5-hour limit — resets 2:20am (Europe/Istanbul). sk-abcdefghijklmnop"
    });
    std::fs::write(
        &script,
        json!({"stdout": [result.to_string()], "exit_code": 1}).to_string(),
    )
    .expect("write Claude quota fixture");
    o.write(
        "ratchet.yaml",
        &format!(
            "agents:\n  claude:\n    backend: runner\n    adapter: claude_code\n    model: opus\n    runner:\n      executable_path: {}\n      extra_args: ['--fake-script', {}]\nroles:\n  planner: claude\n",
            yaml_path(&fake_runner_path()),
            yaml_path(&script),
        ),
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    let server = o.serve(&[]);
    assert_eq!(
        post(&mut o, &server, "/v1/rooms", &json!({"name": "Design"})).0,
        201
    );
    let operation = run_operation(
        &mut o,
        &server,
        "room-ask",
        &json!({"target": "@planner", "prompt": "Plan a test", "by": "utku"}),
    );
    assert_eq!(operation["status"], "failed", "{operation}");
    let error = operation["error"]["message"]
        .as_str()
        .expect("error message");
    assert!(error.contains("5-hour limit — resets 2:20am"), "{error}");
    assert!(!error.contains("sk-abcdefghijklmnop"), "{error}");
    assert_eq!(o.ledger().rows("runs")[0]["status"], "failed");
    drop(server);
    o.finish();
}

/// `ask`, the Room commands (create, list, ask, decide, why, seats,
/// freeze refusal, resume, close) and an asynchronous discussion.
#[test]
fn desktop_api_ask_rooms_and_discussions() {
    let Some(mut o) = Oracle::native("desktop_api_ask_rooms_and_discussions", Slice::R8(2)) else {
        return;
    };
    let decision = json!({
        "schema_version": "ratchet.room_decision.v1",
        "outcome": "accept",
        "statement": "Cache reads only.",
        "rationale": "Writes stay simple.",
    });
    let fake = FakeOpenAi::start(vec![
        FakeResponse::completion("Hello from the planner.", 10, 5),
        FakeResponse::completion("Start with the read path.", 10, 5),
        FakeResponse::completion(&decision.to_string(), 20, 10),
        FakeResponse::completion("Architect: a read-through cache fits.", 10, 5),
        FakeResponse::completion("Synthesis: adopt it behind a flag.", 10, 5),
    ]);
    o.placeholder(&fake.port().to_string(), "<port>");
    o.set_env("OPENAI_API_KEY", "sk-oracle-test-key");
    let base_url = fake.base_url();
    o.write(
        "ratchet.yaml",
        &format!(
            "agents:\n{}{}roles:\n  planner: pl\n  implementer: codex\n  architect: pl\n  moderator: pl\n",
            api_agent("pl", &base_url),
            api_agent("codex", &base_url),
        ),
    );
    o.write("protocols/solo.yaml", SOLO);
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    let server = o.serve(&[]);

    // ask
    let (status, bad_role) = post(
        &mut o,
        &server,
        "/v1/operations/ask",
        &json!({"agent": "pl", "prompt": "Hi", "role": "wizard"}),
    );
    assert_eq!(status, 422, "{bad_role}");
    let asked = run_operation(
        &mut o,
        &server,
        "ask",
        &json!({"agent": "pl", "prompt": "Say hello."}),
    );
    assert_eq!(asked["status"], "succeeded", "{asked}");
    assert_eq!(asked["result"]["output"], "Hello from the planner.");
    assert_eq!(asked["result"]["run"]["status"], "succeeded");
    let unknown = run_operation(
        &mut o,
        &server,
        "ask",
        &json!({"agent": "nobody", "prompt": "Hi"}),
    );
    assert_eq!(unknown["status"], "failed", "{unknown}");

    // Rooms
    let (status, created) = post(&mut o, &server, "/v1/rooms", &json!({"name": "Design"}));
    assert_eq!(status, 201, "{created}");
    let room_id = created["id"].as_str().expect("room id").to_owned();
    let (status, rooms) = get(&mut o, &server, "/v1/rooms");
    assert_eq!(status, 200, "{rooms}");
    assert_eq!(rooms[0]["room"]["id"], room_id.as_str());
    assert_eq!(rooms[0]["current"], true);

    let exchange = run_operation(
        &mut o,
        &server,
        "room-ask",
        &json!({"target": "@planner", "prompt": "Where do we start?", "by": "utku", "room": "Design"}),
    );
    assert_eq!(exchange["status"], "succeeded", "{exchange}");
    assert_eq!(
        exchange["result"]["reply"]["content"],
        "Start with the read path."
    );
    assert_eq!(exchange["result"]["role"], "planner");

    let decided = run_operation(
        &mut o,
        &server,
        "room-decide",
        &json!({"target": "@planner", "question": "Cache writes too?", "by": "utku"}),
    );
    assert_eq!(decided["status"], "succeeded", "{decided}");
    let decision_id = decided["result"]["decision"]["id"]
        .as_str()
        .expect("decision id")
        .to_owned();
    let (status, why) = get(&mut o, &server, &format!("/v1/decisions/{decision_id}/why"));
    assert_eq!(status, 200, "{why}");
    assert_eq!(why["decision"]["id"], decision_id.as_str(), "{why}");
    let (status, unknown) = get(&mut o, &server, "/v1/decisions/ffffffff/why");
    assert_eq!(status, 404, "{unknown}");

    let (status, seat) = post(
        &mut o,
        &server,
        &format!("/v1/rooms/{room_id}/seats"),
        &json!({"role": "reviewer", "agent": "codex"}),
    );
    assert_eq!(status, 200, "{seat}");
    assert_eq!(seat["room"]["id"], room_id.as_str());
    let (status, refused) = post(
        &mut o,
        &server,
        "/v1/rooms/Design/freeze",
        &json!({"by": "utku", "from_message": "ffffffff"}),
    );
    assert!(matches!(status, 404 | 409), "{status}: {refused}");
    let (status, resumed) = post(&mut o, &server, "/v1/rooms/Design/resume", &json!({}));
    assert_eq!(status, 200, "{resumed}");
    assert!(!resumed["feed"].as_array().expect("feed").is_empty());
    let (status, closed) = post(&mut o, &server, "/v1/rooms/Design/close", &json!({}));
    assert_eq!(status, 200, "{closed}");
    assert_eq!(closed["status"], "closed");
    let (status, unknown) = post(&mut o, &server, "/v1/rooms/Nowhere/close", &json!({}));
    assert_eq!(status, 404, "{unknown}");

    // An asynchronous discussion, then its view.
    let (status, outside) = post(
        &mut o,
        &server,
        "/v1/operations/discuss",
        &json!({"topic": "Cache?", "protocol": "../outside.yaml"}),
    );
    assert_eq!(status, 409, "{outside}");
    assert_eq!(outside["detail"]["code"], "invalid_input");
    let discussed = run_operation(
        &mut o,
        &server,
        "discuss",
        &json!({"topic": "Cache?", "protocol": "protocols/solo.yaml"}),
    );
    assert_eq!(discussed["status"], "succeeded", "{discussed}");
    let view = &discussed["result"];
    assert_eq!(view["version"], "ratchet.discussion.v1", "{view}");
    let execution = view["execution_id"]
        .as_str()
        .expect("execution id")
        .to_owned();
    let (status, inspected) = get(&mut o, &server, &format!("/v1/discussions/{execution}"));
    assert_eq!(status, 200, "{inspected}");
    assert_eq!(inspected["execution_id"], execution.as_str());
    let (status, unknown) = get(&mut o, &server, "/v1/discussions/ffffffff");
    assert_eq!(status, 404, "{unknown}");

    drop(server);
    o.attach("openai_requests", fake.finish());
    o.finish();
}

/// `GET /v1/discussions`: the recent discussions (`ratchet status`'s panel),
/// newest first.
#[test]
fn desktop_api_discussion_list() {
    let Some(mut o) = Oracle::native("desktop_api_discussion_list", Slice::R8(5)) else {
        return;
    };
    let fake = FakeOpenAi::start(vec![
        FakeResponse::completion("Architect: cache reads.", 10, 5),
        FakeResponse::completion("Synthesis: cache reads.", 10, 5),
    ]);
    o.placeholder(&fake.port().to_string(), "<port>");
    o.set_env("OPENAI_API_KEY", "sk-oracle-test-key");
    o.write(
        "ratchet.yaml",
        &format!(
            "agents:\n{}roles:\n  architect: pl\n  moderator: pl\n",
            api_agent("pl", &fake.base_url()),
        ),
    );
    o.write("protocols/solo.yaml", SOLO);
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    let server = o.serve(&[]);

    let (status, empty) = get(&mut o, &server, "/v1/discussions");
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty, json!([]));
    let discussed = run_operation(
        &mut o,
        &server,
        "discuss",
        &json!({"topic": "Cache?", "protocol": "protocols/solo.yaml"}),
    );
    assert_eq!(discussed["status"], "succeeded", "{discussed}");
    let (status, listed) = get(&mut o, &server, "/v1/discussions");
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{listed}");
    assert_eq!(listed[0], discussed["result"]);

    drop(server);
    o.attach("openai_requests", fake.finish());
    o.finish();
}

/// `GET /v1/status/report`: the `ratchet status` report (`ratchet-api`
/// `StatusReport`), whose agent rows carry the model and the auth
/// statement the desktop Agents screen shows; never a secret.
#[test]
fn desktop_api_status_report() {
    let Some(mut o) = Oracle::native("desktop_api_status_report", Slice::R8(6)) else {
        return;
    };
    o.set_env("OPENAI_API_KEY", "sk-oracle-test-key");
    o.write(
        "ratchet.yaml",
        &format!(
            "agents:\n{}  hx:\n    backend: runner\n    adapter: codex_cli\n    runner:\n      executable_path: {exe}\n      grant: read_only\n",
            api_agent("gpt", "http://127.0.0.1:9/v1"),
            exe = yaml_path(&fake_runner_path()),
        ),
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    let server = o.serve(&[]);

    let (status, report) = get(&mut o, &server, "/v1/status/report");
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["state"], "ready", "{report}");
    assert_eq!(
        report["agents"],
        json!([
            {"adapter": "openai_compatible", "auth": "configured", "backend": "api", "model_display": "oracle-model", "configured_model": "oracle-model", "name": "gpt"},
            {"adapter": "codex_cli", "auth": "runner-owned auth", "backend": "runner", "model_display": "- · grant:read_only", "name": "hx"},
        ]),
        "{report}"
    );
    assert!(
        !report.to_string().contains("sk-oracle-test-key"),
        "{report}"
    );
    assert!(
        report["tasks"].is_array() && report["workspace"]["id"].is_string(),
        "{report}"
    );
    drop(server);

    // The statement follows the server's own environment.
    o.remove_env("OPENAI_API_KEY");
    let server = o.serve(&[]);
    let (_, report) = get(&mut o, &server, "/v1/status/report");
    assert_eq!(report["agents"][0]["auth"], "not configured", "{report}");
    drop(server);
    o.finish();
}
