//! Bounded discussions (SPEC §27 P5.2–P5.4): `ratchet discuss` runs a
//! declarative protocol over the conversation bus inside a dedicated Room,
//! records durable outcome observations and escalates what needs a human;
//! `ratchet inspect-discussion` and `status` rebuild progress from the ledger
//! without invoking anyone.
//!
//! Protocol participants may not carry runner `extra_args`, so API agents
//! (served by the fake OpenAI server) take most seats, and the one runner
//! seat reads its fake script from `.fake-runner.json` in the workspace.

use ratchet_e2e::fake_openai::{FakeOpenAi, FakeResponse};
use ratchet_e2e::scripts::codex_step;
use ratchet_e2e::{Oracle, Slice, fake_runner_path, sha256_hex, yaml_path};
use serde_json::{Map, Value, json};

type Row = Map<String, Value>;

const TEST_KEY: &str = "sk-oracle-test-key";
const TOPIC: &str = "Should we adopt Redis for caching?";

fn api_agent(name: &str, base_url: &str, model: &str) -> String {
    format!(
        "  {name}:\n    backend: api\n    adapter: openai_compatible\n    model: {model}\n    base_url: {base_url}\n"
    )
}

fn budgets(turns: u32) -> String {
    format!(
        "communication:\n  budgets:\n    max_agent_turns: {turns}\n    max_blocking_messages: 3\n"
    )
}

/// Four API agents bound to the bundled debate's four roles.
fn debate_config(base_url: &str, turns: Option<u32>) -> String {
    let mut text = String::from("agents:\n");
    for name in ["arch", "crit", "repo", "mod"] {
        text.push_str(&api_agent(name, base_url, "oracle-model"));
    }
    text.push_str(
        "roles:\n  architect: arch\n  critic: crit\n  repository_expert: repo\n  moderator: mod\n",
    );
    if let Some(turns) = turns {
        text.push_str(&budgets(turns));
    }
    text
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

fn quick_definition() -> Value {
    json!([
        "ratchet.protocol.definition.v1",
        "quick",
        "2",
        [
            ["architect", ["read_only_access"]],
            ["critic", []],
            ["moderator", []]
        ],
        [
            [
                "opinions",
                ["architect", "critic"],
                [["architect", "critic", ["opinion"], false]],
                ["note", "opinion"],
                [2, 0],
                [["architect", "opinion"], ["critic", "opinion"]],
                [false, false]
            ],
            [
                "wrap",
                ["moderator"],
                [],
                ["note", "synthesis"],
                [1, 0],
                [["moderator", "synthesis"]],
                [true, false]
            ]
        ],
        [true],
        null
    ])
}

fn debate_definition() -> Value {
    let trio = ["architect", "critic", "repository_expert"];
    let stage = |id: &str, kind: &str| {
        json!([
            id,
            trio,
            [],
            ["note", kind],
            [3, 0],
            trio.iter().map(|r| json!([r, kind])).collect::<Vec<_>>(),
            [false, false]
        ])
    };
    json!([
        "ratchet.protocol.definition.v1",
        "debate",
        "1",
        [
            ["architect", []],
            ["critic", []],
            ["repository_expert", []],
            ["moderator", []]
        ],
        [
            stage("independent_analysis", "opinion"),
            stage("critique", "challenge"),
            stage("rebuttal", "rebuttal"),
            [
                "synthesis",
                ["moderator"],
                [],
                ["note", "synthesis"],
                [1, 0],
                [["moderator", "synthesis"]],
                [true, false]
            ]
        ],
        [true],
        [["critique", "rebuttal"], 3]
    ])
}

/// The debate's expanded schedule: (stage, occurrence, roles).
fn debate_schedule() -> Vec<(&'static str, u32, Vec<&'static str>)> {
    let trio = vec!["architect", "critic", "repository_expert"];
    let mut schedule = vec![("independent_analysis", 0, trio.clone())];
    for round in 0..3 {
        schedule.push(("critique", round, trio.clone()));
        schedule.push(("rebuttal", round, trio.clone()));
    }
    schedule.push(("synthesis", 0, vec!["moderator"]));
    schedule
}

fn quick_schedule() -> Vec<(&'static str, u32, Vec<&'static str>)> {
    vec![
        ("opinions", 0, vec!["architect", "critic"]),
        ("wrap", 0, vec!["moderator"]),
    ]
}

/// One scripted completion per protocol turn.
fn completions(n: usize, label: &str) -> Vec<FakeResponse> {
    (1..=n)
        .map(|i| FakeResponse::completion(&format!("{label} turn {i}: a short position."), 10, 5))
        .collect()
}

fn start(name: &str, responses: Vec<FakeResponse>) -> Option<(Oracle, FakeOpenAi)> {
    let mut o = Oracle::start(name, Slice::R5)?;
    let server = FakeOpenAi::start(responses);
    o.placeholder(&server.port().to_string(), "<port>");
    o.set_env("OPENAI_API_KEY", TEST_KEY);
    Some((o, server))
}

fn parse(stdout: &str) -> Value {
    serde_json::from_str(stdout.trim()).unwrap_or_else(|err| panic!("{err}: {stdout}"))
}

fn text<'a>(row: &'a Row, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Digest re-derivation: every pinned identity is a SHA-256 over a frozen v1
// array encoding (compact JSON, ASCII), normalized away in the artifact.
// ---------------------------------------------------------------------------

fn compact(value: &Value) -> String {
    serde_json::to_string(value).expect("serialize")
}

fn digest(prefix: &str, text: &str) -> String {
    format!("{prefix}{}", sha256_hex(text))
}

fn stage_key(
    protocol: (&str, &str),
    execution_key: &str,
    stage: &str,
    occurrence: u32,
    room: &str,
) -> String {
    digest(
        "stage:v1:",
        &compact(&json!([
            "ratchet.stage.identity.v1",
            protocol.0,
            protocol.1,
            execution_key,
            stage,
            occurrence,
            room,
            null
        ])),
    )
}

fn request_id(execution_id: &str, stage_key: &str, role: &str) -> String {
    digest(
        "protocol-request:v1:",
        &compact(&json!([
            "ratchet.protocol.request.v1",
            execution_id,
            stage_key,
            role
        ])),
    )
}

fn api_fingerprint(agent: &str, base_url: &str, model: &str) -> String {
    digest(
        "participant-config:v1:",
        &compact(&json!([
            "ratchet.protocol.participant-config.v1",
            agent,
            "api",
            "openai_compatible",
            model,
            base_url,
            null,
            null,
            null,
            [],
            null,
            null
        ])),
    )
}

/// A codex runner seat: every capability the adapter declares, sorted;
/// `timeout_seconds` is a float; delivery always runs read-only.
fn runner_fingerprint(agent: &str, workspace: &str) -> String {
    let mut caps = vec![
        "read_only_access",
        "workspace_write",
        "shell_execution",
        "git_operations",
        "tool_event_stream",
        "token_usage_reporting",
        "model_selection",
        "structured_output",
    ];
    caps.sort_unstable();
    digest(
        "participant-config:v1:",
        &compact(&json!([
            "ratchet.protocol.participant-config.v1",
            agent,
            "runner",
            "codex_cli",
            "oracle-model",
            null,
            fake_runner_path().to_string_lossy(),
            30.0,
            true,
            caps,
            "read_only",
            workspace
        ])),
    )
}

fn bindings(rows: &[(&str, &str, String)]) -> String {
    compact(&json!([
        "ratchet.protocol.bindings.v1",
        rows.iter()
            .map(|(role, agent, fingerprint)| json!([role, agent, fingerprint]))
            .collect::<Vec<_>>()
    ]))
}

/// Scoped ledger progress as `ledger_revision` fingerprints it: event
/// sequences (observations excluded), message ids, and referenced runs.
fn ledger_revision(o: &Oracle, room: &str) -> String {
    let ledger = o.ledger();
    let runs = ledger.rows("runs");
    let events: Vec<Row> = ledger
        .rows("event_log")
        .into_iter()
        .filter(|e| {
            e["room_id"].as_str() == Some(room)
                && e["task_id"].is_null()
                && e["type"] != "protocol_outcome_recorded"
        })
        .collect();
    let sequences: Vec<i64> = events
        .iter()
        .filter_map(|e| e["sequence"].as_i64())
        .collect();
    let mut run_ids: Vec<String> = events
        .iter()
        .flat_map(|e| {
            serde_json::from_str::<Vec<String>>(text(e, "references_json")).unwrap_or_default()
        })
        .filter_map(|r| r.strip_prefix("run:").map(str::to_owned))
        .collect();
    run_ids.sort();
    run_ids.dedup();
    let run_rows: Vec<Value> = run_ids
        .iter()
        .map(|id| {
            let status = runs
                .iter()
                .find(|r| r["id"] == *id)
                .map_or(Value::Null, |r| r["status"].clone());
            json!([id, status])
        })
        .collect();
    let mut messages: Vec<String> = ledger
        .rows("messages")
        .into_iter()
        .filter(|m| m["room_id"].as_str() == Some(room) && m["task_id"].is_null())
        .map(|m| text(&m, "id").to_owned())
        .collect();
    messages.sort();
    sha256_hex(&compact(&json!([sequences, messages, run_rows])))
}

/// Pinned inputs and deterministic identities of one execution, re-derived.
fn check_execution(
    o: &Oracle,
    execution: &Row,
    definition: &Value,
    schedule: &[(&str, u32, Vec<&str>)],
    expected_bindings: &str,
) {
    let snapshot = text(execution, "definition_snapshot");
    assert_eq!(snapshot, compact(definition), "definition encoding");
    assert_eq!(
        text(execution, "definition_digest"),
        digest("protocol-definition:v1:", snapshot)
    );
    assert_eq!(text(execution, "bindings_snapshot"), expected_bindings);
    assert_eq!(execution["runner_version"], "ratchet.protocol.runner.v1");

    let protocol = (
        definition[1].as_str().expect("name"),
        definition[2].as_str().expect("version"),
    );
    let id = text(execution, "id");
    let key = text(execution, "execution_key");
    let room = text(execution, "room_id");
    let messages = o.ledger().rows("messages");
    let requests: Vec<&Row> = messages
        .iter()
        .filter(|m| m["sender"] == "ratchet:protocol" && m["room_id"] == room)
        .collect();
    let mut expected = Vec::new();
    for (stage, occurrence, roles) in schedule {
        let skey = stage_key(protocol, key, stage, *occurrence, room);
        for role in roles {
            expected.push((request_id(id, &skey, role), skey.clone(), *role));
        }
    }
    assert!(!requests.is_empty());
    for (request, (rid, skey, role)) in requests.iter().zip(&expected) {
        assert_eq!(request["id"], *rid, "request identity");
        assert_eq!(request["stage_key"], *skey, "stage identity");
        assert_eq!(request["recipient_role"], *role);
        assert_eq!(request["type"], "note");
        for reply in messages
            .iter()
            .filter(|m| m["reply_to_id"] == request["id"])
        {
            assert_eq!(reply["stage_key"], *skey, "replies stay in their stage");
            assert_eq!(reply["recipient"], "ratchet:protocol");
        }
    }
}

/// Outcome observations of the room, in order.
fn observations(o: &Oracle, room: &str) -> Vec<Value> {
    o.ledger()
        .rows("event_log")
        .into_iter()
        .filter(|e| e["type"] == "protocol_outcome_recorded" && e["room_id"] == room)
        .map(|e| parse(text(&e, "content")))
        .collect()
}

fn only_row(o: &Oracle, table: &str) -> Row {
    let mut rows = o.ledger().rows(table);
    assert_eq!(rows.len(), 1, "{table}: {rows:?}");
    rows.remove(0)
}

// ---------------------------------------------------------------------------

#[test]
fn discuss_debate_completes() {
    let Some((mut o, server)) = start("discuss_debate_completes", completions(22, "debate")) else {
        return;
    };
    let base_url = server.base_url();
    o.write("ratchet.yaml", &debate_config(&base_url, Some(22)));
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let run = o.ratchet_exact(&["discuss", TOPIC, "--json"]);
    assert_eq!(run.exit_code, 0, "{run:?}");
    let view = parse(&run.stdout);
    assert_eq!(view["version"], "ratchet.discussion.v1");
    assert_eq!(view["protocol"], json!({"name": "debate", "version": "1"}));
    assert_eq!(view["progress"]["status"], "complete");
    assert_eq!(view["progress"]["completed_stages"], 8);
    assert_eq!(view["progress"]["total_stages"], 8);
    assert_eq!(view["outputs"].as_array().map(Vec::len), Some(22));
    assert_eq!(view["last_observation"]["stop_reason"], "complete");
    assert_eq!(view["last_observation"]["stale"], false);
    assert!(view["escalation"].is_null());
    let id = view["execution_id"].as_str().expect("id").to_owned();

    let listed = o.ratchet(&["inspect-discussion", &id[..8]]);
    assert_eq!(listed.exit_code, 0, "{listed:?}");
    assert!(
        listed.stdout.contains("synthesis [0] / mod / synthesis"),
        "{listed:?}"
    );
    let inspected = o.ratchet_exact(&["inspect-discussion", &id, "--json"]);
    assert_eq!(inspected.exit_code, 0, "{inspected:?}");
    assert_eq!(
        parse(&inspected.stdout),
        view,
        "inspection is the run's own view"
    );
    let status = o.ratchet(&["status"]);
    assert_eq!(status.exit_code, 0, "{status:?}");
    assert!(status.stdout.contains("Current Room:"), "{status:?}");

    // Resuming a complete discussion re-reads the ledger: no provider call,
    // no second (identical) observation.
    let again = o.ratchet_exact(&["discuss", "--resume", &id[..8], "--json"]);
    assert_eq!(again.exit_code, 0, "{again:?}");

    let requests = server.finish();
    assert_eq!(requests.as_array().map(Vec::len), Some(22));
    o.attach("openai_requests", requests);

    let room = only_row(&o, "rooms");
    assert_eq!(room["name"], TOPIC);
    assert_eq!(room["status"], "open");
    let workspace = only_row(&o, "workspaces");
    assert_eq!(workspace["active_room_id"], room["id"]);
    let execution = only_row(&o, "protocol_executions");
    assert_eq!(execution["room_id"], room["id"]);
    assert_eq!(execution["topic"], TOPIC);
    let expected_bindings = bindings(&[
        (
            "architect",
            "arch",
            api_fingerprint("arch", &base_url, "oracle-model"),
        ),
        (
            "critic",
            "crit",
            api_fingerprint("crit", &base_url, "oracle-model"),
        ),
        (
            "repository_expert",
            "repo",
            api_fingerprint("repo", &base_url, "oracle-model"),
        ),
        (
            "moderator",
            "mod",
            api_fingerprint("mod", &base_url, "oracle-model"),
        ),
    ]);
    check_execution(
        &o,
        &execution,
        &debate_definition(),
        &debate_schedule(),
        &expected_bindings,
    );

    let ledger = o.ledger();
    assert_eq!(ledger.count("messages"), 44);
    assert_eq!(ledger.count("runs"), 22);
    assert_eq!(ledger.count("tasks"), 0, "a discussion creates no task");
    assert_eq!(ledger.count("decisions"), 0);
    let room_id = text(&room, "id").to_owned();
    let outcomes = observations(&o, &room_id);
    assert_eq!(outcomes.len(), 1, "unchanged observations are deduplicated");
    assert_eq!(
        outcomes[0]["ledger_revision"],
        ledger_revision(&o, &room_id)
    );
    o.finish();
}

#[test]
fn discuss_budget_escalation_and_resume() {
    let Some((mut o, server)) = start(
        "discuss_budget_escalation_and_resume",
        completions(22, "budget"),
    ) else {
        return;
    };
    let base_url = server.base_url();
    o.write("ratchet.yaml", &debate_config(&base_url, None));
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    // The default allowance is 16 turns; the debate needs 22.
    let first = o.ratchet(&["discuss", TOPIC]);
    assert_eq!(first.exit_code, 1, "{first:?}");
    assert!(
        first
            .stdout
            .contains("Human action needed: budget_exhausted"),
        "{first:?}"
    );
    let id = only_row(&o, "protocol_executions")["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let escalated = o.ratchet_exact(&["inspect-discussion", &id[..8], "--json"]);
    assert_eq!(escalated.exit_code, 0, "{escalated:?}");
    let view = parse(&escalated.stdout);
    assert_eq!(view["escalation"]["stop_reason"], "budget_exhausted");
    assert_eq!(view["escalation"]["budget_scope"], "aggregate");
    assert_eq!(view["escalation"]["budget_dimension"], "turn");
    assert_eq!(view["outputs"].as_array().map(Vec::len), Some(16));
    assert_eq!(o.ratchet(&["status"]).exit_code, 0);

    // Resuming under the same allowance changes nothing.
    let blocked = o.ratchet_exact(&["discuss", "--resume", &id, "--json"]);
    assert_eq!(blocked.exit_code, 1, "{blocked:?}");
    let room_id = only_row(&o, "rooms")["id"]
        .as_str()
        .expect("room")
        .to_owned();
    assert_eq!(observations(&o, &room_id).len(), 1);

    // An explicit allowance increase lets resume finish the schedule.
    o.write("ratchet.yaml", &debate_config(&base_url, Some(22)));
    let resumed = o.ratchet_exact(&["discuss", "--resume", &id[..8], "--json"]);
    assert_eq!(resumed.exit_code, 0, "{resumed:?}");
    let view = parse(&resumed.stdout);
    assert_eq!(view["progress"]["status"], "complete");
    assert_eq!(view["observations"].as_array().map(Vec::len), Some(2));
    assert!(view["escalation"].is_null());

    let requests = server.finish();
    assert_eq!(requests.as_array().map(Vec::len), Some(22));
    o.attach("openai_requests", requests);
    let ledger = o.ledger();
    assert_eq!(ledger.count("runs"), 22, "no delivery is ever repeated");
    let outcomes = observations(&o, &room_id);
    assert_eq!(outcomes[0]["stop_reason"], "budget_exhausted");
    assert_eq!(outcomes[0]["stage"], "critique");
    assert_eq!(outcomes[0]["occurrence"], 2);
    assert_eq!(outcomes[0]["refusal_code"], "budget_exhausted");
    assert_eq!(
        outcomes[1]["ledger_revision"],
        ledger_revision(&o, &room_id)
    );
    let execution = only_row(&o, "protocol_executions");
    let expected_bindings = bindings(&[
        (
            "architect",
            "arch",
            api_fingerprint("arch", &base_url, "oracle-model"),
        ),
        (
            "critic",
            "crit",
            api_fingerprint("crit", &base_url, "oracle-model"),
        ),
        (
            "repository_expert",
            "repo",
            api_fingerprint("repo", &base_url, "oracle-model"),
        ),
        (
            "moderator",
            "mod",
            api_fingerprint("mod", &base_url, "oracle-model"),
        ),
    ]);
    check_execution(
        &o,
        &execution,
        &debate_definition(),
        &debate_schedule(),
        &expected_bindings,
    );
    o.finish();
}

#[test]
fn discuss_refusals() {
    let Some((mut o, server)) = start("discuss_refusals", Vec::new()) else {
        return;
    };
    let base_url = server.base_url();

    let early = o.ratchet_exact(&["discuss", TOPIC, "--json"]);
    assert_eq!(early.exit_code, 1, "{early:?}");
    let early_inspect = o.ratchet_exact(&["inspect-discussion", "abc", "--json"]);
    assert_eq!(early_inspect.exit_code, 1, "{early_inspect:?}");

    let usage: &[&[&str]] = &[
        &["discuss", "--json"],
        &["discuss", "   ", "--json"],
        &["discuss", TOPIC, "--resume", "abc", "--json"],
        &[
            "discuss",
            "--resume",
            "abc",
            "--protocol",
            "p.yaml",
            "--json",
        ],
        &["discuss", "--json", "--bogus"],
        &["discuss", "a", "b", "--json"],
        &["inspect-discussion", "--json"],
    ];
    for args in usage {
        let step = o.ratchet_exact(args);
        assert_eq!(step.exit_code, 2, "{args:?}: {step:?}");
        let view = parse(&step.stdout);
        assert_eq!(view["error"]["code"], "usage", "{args:?}");
        assert!(view["execution_id"].is_null());
    }
    let plain = o.ratchet(&["discuss"]);
    assert_eq!(plain.exit_code, 2, "{plain:?}");
    assert!(
        plain.stdout.starts_with("ERROR: Supply a topic"),
        "{plain:?}"
    );

    // Roles are required for every protocol participant.
    let mut config = String::from("agents:\n");
    config.push_str(&api_agent("gpt", &base_url, "oracle-model"));
    config.push_str(&format!(
        "  hx:\n    backend: runner\n    adapter: codex_cli\n    model: oracle-model\n    runner:\n      executable_path: {exe}\n      extra_args: ['--verbose']\n      timeout_seconds: 30\n",
        exe = yaml_path(&fake_runner_path())
    ));
    o.write("ratchet.yaml", &config);
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    let no_roles = o.ratchet_exact(&["discuss", TOPIC, "--json"]);
    assert_eq!(no_roles.exit_code, 1, "{no_roles:?}");
    assert!(
        no_roles.stdout.contains("Add roles: bindings"),
        "{no_roles:?}"
    );

    config.push_str(
        "roles:\n  architect: gpt\n  critic: gpt\n  repository_expert: hx\n  moderator: gpt\n",
    );
    o.write("ratchet.yaml", &config);
    // A runner seat with raw extra_args cannot be pinned as non-secret.
    let extra_args = o.ratchet_exact(&["discuss", TOPIC, "--json"]);
    assert_eq!(extra_args.exit_code, 1, "{extra_args:?}");
    assert!(
        extra_args.stdout.contains("Cannot open discussion"),
        "{extra_args:?}"
    );

    let unknown = o.ratchet_exact(&["discuss", "--resume", "nope", "--json"]);
    assert_eq!(unknown.exit_code, 1, "{unknown:?}");
    assert!(
        unknown.stdout.contains("Discussion does not exist."),
        "{unknown:?}"
    );
    let unknown_inspect = o.ratchet(&["inspect-discussion", "nope"]);
    assert_eq!(unknown_inspect.exit_code, 1, "{unknown_inspect:?}");

    // Custom protocol files: strict loading, schedule admission, bindings.
    o.write(
        "protocols/dup.yaml",
        &QUICK.replacen("version: \"2\"", "version: \"2\"\nversion: \"3\"", 1),
    );
    o.write("protocols/extra.yaml", &format!("{QUICK}extra: true\n"));
    o.write(
        "protocols/badrole.yaml",
        &QUICK.replacen("role: critic", "role: wizard", 1),
    );
    o.write(
        "protocols/notype.yaml",
        &QUICK.replacen("version: \"2\"", "version: 2", 1),
    );
    o.write(
        "protocols/nonote.yaml",
        &QUICK.replacen("[note, opinion]", "[opinion]", 1),
    );
    o.write("protocols/quick.yaml", QUICK);
    config = config.replace("  repository_expert: hx\n", "");
    o.write("ratchet.yaml", &config);
    for file in [
        "protocols/dup.yaml",
        "protocols/extra.yaml",
        "protocols/badrole.yaml",
        "protocols/notype.yaml",
        "protocols/missing.yaml",
        // architect requires read_only_access, which an API seat lacks
        "protocols/quick.yaml",
    ] {
        let step = o.ratchet_exact(&["discuss", TOPIC, "--protocol", file, "--json"]);
        assert_eq!(step.exit_code, 1, "{file}: {step:?}");
        assert_eq!(
            parse(&step.stdout)["error"]["code"],
            "invalid_input",
            "{file}"
        );
    }
    let nonote = o.ratchet_exact(&[
        "discuss",
        TOPIC,
        "--protocol",
        "protocols/nonote.yaml",
        "--json",
    ]);
    assert_eq!(nonote.exit_code, 1, "{nonote:?}");
    assert_eq!(
        parse(&nonote.stdout)["error"]["code"],
        "policy_refused",
        "{nonote:?}"
    );
    let text_refusal = o.ratchet(&["discuss", TOPIC, "--protocol", "protocols/nonote.yaml"]);
    assert_eq!(text_refusal.exit_code, 1, "{text_refusal:?}");

    assert_eq!(server.finish().as_array().map(Vec::len), Some(0));
    let ledger = o.ledger();
    assert_eq!(ledger.count("rooms"), 0, "refusals persist nothing");
    assert_eq!(ledger.count("protocol_executions"), 0);
    assert_eq!(ledger.count("messages"), 0);
    o.finish();
}

#[test]
fn discuss_custom_protocol_with_runner_seat() {
    let Some((mut o, server)) = start(
        "discuss_custom_protocol_with_runner_seat",
        vec![
            FakeResponse::completion("Critic: caching adds a failure mode.", 10, 5),
            FakeResponse::completion("Synthesis: adopt Redis behind a flag.", 10, 5),
        ],
    ) else {
        return;
    };
    let base_url = server.base_url();
    let config = format!(
        "agents:\n  hx:\n    backend: runner\n    adapter: codex_cli\n    model: oracle-model\n    runner:\n      executable_path: {exe}\n      timeout_seconds: 30\n{crit}{mod_}roles:\n  architect: hx\n  critic: crit\n  moderator: mod\n",
        exe = yaml_path(&fake_runner_path()),
        crit = api_agent("crit", &base_url, "oracle-model"),
        mod_ = api_agent("mod", &base_url, "oracle-model"),
    );
    o.write("ratchet.yaml", &config);
    o.write("protocols/quick.yaml", QUICK);
    o.write(
        ".fake-runner.json",
        &json!({"steps": [codex_step("Architect: a read-through cache fits.")]}).to_string(),
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let topic = "Önbellek için Redis mi?";
    let run = o.ratchet(&["discuss", topic, "--protocol", "protocols/quick.yaml"]);
    assert_eq!(run.exit_code, 0, "{run:?}");
    assert!(run.stdout.contains("Protocol: quick v2"), "{run:?}");
    let id = only_row(&o, "protocol_executions")["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let inspected = o.ratchet_exact(&["inspect-discussion", &id, "--json"]);
    assert_eq!(inspected.exit_code, 0, "{inspected:?}");
    let view = parse(&inspected.stdout);
    assert_eq!(view["topic"], topic);
    assert_eq!(
        view["progress"]["synthesis_message_ids"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(o.ratchet(&["status"]).exit_code, 0);

    let requests = server.finish();
    assert_eq!(requests.as_array().map(Vec::len), Some(2));
    o.attach("openai_requests", requests);
    o.capture_files(&["protocols/quick.yaml"]);

    let execution = only_row(&o, "protocol_executions");
    let workspace = o.workspace().to_string_lossy().into_owned();
    let expected_bindings = bindings(&[
        ("architect", "hx", runner_fingerprint("hx", &workspace)),
        (
            "critic",
            "crit",
            api_fingerprint("crit", &base_url, "oracle-model"),
        ),
        (
            "moderator",
            "mod",
            api_fingerprint("mod", &base_url, "oracle-model"),
        ),
    ]);
    check_execution(
        &o,
        &execution,
        &quick_definition(),
        &quick_schedule(),
        &expected_bindings,
    );
    let room = only_row(&o, "rooms");
    assert_eq!(room["name"], topic);
    let runs = o.ledger().rows("runs");
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0]["agent"], "hx");
    assert_eq!(runs[0]["role"], "architect");
    o.finish();
}

#[test]
fn discuss_request_failure_and_drift() {
    let mut responses = vec![
        FakeResponse::completion("Architect: yes.", 10, 5),
        FakeResponse::error(500, r#"{"error":{"message":"upstream exploded"}}"#),
    ];
    responses.extend(completions(3, "second"));
    let Some((mut o, server)) = start("discuss_request_failure_and_drift", responses) else {
        return;
    };
    let base_url = server.base_url();
    let config = |critic_model: &str| {
        format!(
            "agents:\n{}{}{}roles:\n  architect: arch\n  critic: crit\n  moderator: mod\n",
            api_agent("arch", &base_url, "oracle-model"),
            api_agent("crit", &base_url, critic_model),
            api_agent("mod", &base_url, "oracle-model"),
        )
    };
    // Without a read-only capability requirement, API seats qualify.
    let protocol = QUICK.replacen("\n    required_capabilities: [read_only_access]", "", 1);
    o.write("protocols/quick.yaml", &protocol);
    o.write("ratchet.yaml", &config("oracle-model"));
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let failed = o.ratchet_exact(&[
        "discuss",
        TOPIC,
        "--protocol",
        "protocols/quick.yaml",
        "--json",
    ]);
    assert_eq!(failed.exit_code, 1, "{failed:?}");
    let view = parse(&failed.stdout);
    assert_eq!(view["escalation"]["stop_reason"], "request_failed");
    assert_eq!(view["escalation"]["refusal_code"], "request_failed");
    let id = view["execution_id"].as_str().expect("id").to_owned();

    // A failed request is never retried.
    let again = o.ratchet(&["discuss", "--resume", &id]);
    assert_eq!(again.exit_code, 1, "{again:?}");
    assert!(
        again.stdout.contains("Human action needed: request_failed"),
        "{again:?}"
    );

    // Changing a pinned participant's configuration refuses the resume.
    o.write("ratchet.yaml", &config("other-model"));
    let drift = o.ratchet_exact(&["discuss", "--resume", &id[..8], "--json"]);
    assert_eq!(drift.exit_code, 1, "{drift:?}");
    let view = parse(&drift.stdout);
    assert_eq!(view["last_observation"]["stop_reason"], "input_refused");
    assert_eq!(
        view["last_observation"]["refusal_code"],
        "configuration_drift"
    );
    assert_eq!(view["observations"].as_array().map(Vec::len), Some(2));

    // A new discussion on the same topic gets its own, disambiguated Room.
    let second = o.ratchet(&["discuss", TOPIC, "--protocol", "protocols/quick.yaml"]);
    assert_eq!(second.exit_code, 0, "{second:?}");
    let status = o.ratchet(&["status"]);
    assert_eq!(status.exit_code, 0, "{status:?}");
    assert!(
        status.stdout.contains(&format!("{TOPIC} (2)")),
        "{status:?}"
    );

    let requests = server.finish();
    assert_eq!(requests.as_array().map(Vec::len), Some(5));
    o.attach("openai_requests", requests);
    let ledger = o.ledger();
    assert_eq!(ledger.count("rooms"), 2);
    assert_eq!(ledger.count("protocol_executions"), 2);
    let rooms = ledger.rows("rooms");
    assert_eq!(rooms[1]["name"], format!("{TOPIC} (2)"));
    let runs = ledger.rows("runs");
    assert_eq!(runs[1]["status"], "failed");
    o.finish();
}
