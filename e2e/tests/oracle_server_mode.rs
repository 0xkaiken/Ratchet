//! CLI server mode (SPEC §27 P9): with `RATCHET_SERVER_URL` set, `status`,
//! `task-create`, `message-send`, `approve`, `room graph` and `discuss`
//! call a running `ratchet serve` over REST instead of opening the ledger;
//! every other command still runs locally.

use ratchet_e2e::fake_openai::{FakeOpenAi, FakeResponse};
use ratchet_e2e::scripts::{codex_edit, codex_step, plan_step, review_pass};
use ratchet_e2e::{Oracle, Slice, fake_runner_path, yaml_path};
use serde_json::{Value, json};

const TOKEN: &str = "oracle-server-token";

fn parse(stdout: &str) -> Value {
    serde_json::from_str(stdout.trim()).unwrap_or_else(|err| panic!("{err}: {stdout}"))
}

fn config(script: &std::path::Path) -> String {
    let exe = yaml_path(&fake_runner_path());
    format!(
        "agents:\n  codex:\n    backend: runner\n    adapter: codex_cli\n    runner:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      grant: workspace_write\n      timeout_seconds: 30\n  api:\n    backend: api\n    adapter: openai_compatible\n    model: oracle-model\n    base_url: http://127.0.0.1:9/v1\nroles:\n  planner: api\n  implementer: codex\nverification:\n  program: {exe}\n  args: ['--fake-check', 'hello.txt', 'hello']\n  timeout_seconds: 30\n",
        script = yaml_path(script),
    )
}

/// The REST-backed commands against a running server, their refusals, and
/// the client's own failures (no token, a wrong token, no server).
#[test]
fn server_mode_commands() {
    let Some(mut o) = Oracle::start("server_mode_commands", Slice::R7(3)) else {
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
    o.write("ratchet.yaml", &config(&script));
    o.git_commit_all("initial");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    assert_eq!(o.ratchet(&["room", "create", "Design"]).exit_code, 0);

    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    let server = o.serve(&[]);
    o.set_env(
        "RATCHET_SERVER_URL",
        format!("http://127.0.0.1:{}/", server.port),
    );

    // Builds stay local; approval goes over the wire.
    let build = o.ratchet(&["build", "Create hello.txt", "--agent", "codex"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    let gated = o.ledger().rows("tasks")[0]["id"]
        .as_str()
        .expect("task id")
        .to_owned();

    let status = o.ratchet_exact(&["status"]);
    assert_eq!(status.exit_code, 0, "{status:?}");
    assert_eq!(parse(&status.stdout)["tasks"][0]["id"], json!(gated));

    let created = o.ratchet_exact(&["task-create", "Write the docs \u{2014} all of them"]);
    assert_eq!(created.exit_code, 0, "{created:?}");
    let draft = parse(&created.stdout)["id"]
        .as_str()
        .expect("task id")
        .to_owned();

    for (args, code) in [
        (
            vec![
                "message-send",
                "@planner",
                "Review it.",
                "--by",
                "utku",
                "--room",
                "Design",
            ],
            0,
        ),
        (
            vec![
                "message-send",
                "@planner",
                "And this?",
                "--by",
                "utku",
                "--task",
                &draft,
                "--type",
                "clarification_request",
            ],
            0,
        ),
        (
            vec![
                "message-send",
                "@planner",
                "x",
                "--by",
                "utku",
                "--type",
                "bogus",
            ],
            1,
        ),
        (
            vec![
                "message-send",
                "@planner",
                "x",
                "--by",
                "human:utku",
                "--room",
                "Design",
            ],
            1,
        ),
        (vec!["message-send", "@planner", "x", "--by", "utku"], 1),
        (
            vec![
                "message-send",
                "@planner",
                "x",
                "--by",
                "utku",
                "--room",
                "Nowhere",
            ],
            1,
        ),
        (
            vec![
                "message-send",
                "@nobody",
                "x",
                "--by",
                "utku",
                "--room",
                "Design",
            ],
            1,
        ),
    ] {
        let step = o.ratchet_exact(&args);
        assert_eq!(step.exit_code, code, "{args:?}: {step:?}");
        if code == 1 {
            assert!(step.stdout.starts_with("ERROR "), "{step:?}");
        }
    }

    for (task, by, code) in [
        (draft.as_str(), "utku", 1),
        ("no-such-task", "utku", 1),
        ("", "utku", 1),
        (gated.as_str(), "bad id", 1),
        (&gated[..8], "utku", 0),
        (gated.as_str(), "utku", 1),
    ] {
        let step = o.ratchet(&["approve", task, "--by", by]);
        assert_eq!(step.exit_code, code, "{task} {by}: {step:?}");
    }
    assert_eq!(o.ledger().rows("tasks")[0]["state"], "done");

    let graph = o.ratchet_exact(&["room", "graph", "design"]);
    assert_eq!(graph.exit_code, 0, "{graph:?}");
    assert_eq!(parse(&graph.stdout)["version"], "ratchet.room.graph.v1");
    let missing = o.ratchet_exact(&["room", "graph", "Nowhere", "--json"]);
    assert_eq!(missing.exit_code, 1, "{missing:?}");

    // Commands without a server path still run locally.
    let history = o.ratchet_exact(&["history", "--json"]);
    assert_eq!(history.exit_code, 0, "{history:?}");

    // The client's own failures.
    o.set_env("RATCHET_SERVER_TOKEN", "wrong-token");
    let wrong = o.ratchet(&["status"]);
    assert_eq!(wrong.exit_code, 1, "{wrong:?}");
    assert!(wrong.stdout.contains("ERROR invalid token"), "{wrong:?}");
    o.remove_env("RATCHET_SERVER_TOKEN");
    let tokenless = o.ratchet(&["task-create", "Nope"]);
    assert_eq!(tokenless.exit_code, 1, "{tokenless:?}");
    assert!(
        tokenless
            .stdout
            .contains("ERROR RATCHET_SERVER_TOKEN must be set"),
        "{tokenless:?}"
    );
    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    drop(server);
    let down = o.ratchet(&["status"]);
    assert_eq!(down.exit_code, 1, "{down:?}");
    assert!(
        down.stdout.contains("ERROR server request failed"),
        "{down:?}"
    );
    o.set_env("RATCHET_SERVER_URL", "");
    let local = o.ratchet(&["status"]);
    assert_eq!(local.exit_code, 0, "{local:?}");
    o.finish();
}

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

/// `ratchet discuss` in server mode starts discussions only, with a
/// workspace-relative protocol; the server runs them.
#[test]
fn server_mode_discuss() {
    let Some(mut o) = Oracle::start("server_mode_discuss", Slice::R7(3)) else {
        return;
    };
    let fake = FakeOpenAi::start(vec![
        FakeResponse::completion("Critic: caching adds a failure mode.", 10, 5),
        FakeResponse::completion("Synthesis: adopt Redis behind a flag.", 10, 5),
        FakeResponse::completion("Critic: again, a failure mode.", 10, 5),
        FakeResponse::completion("Synthesis: still behind a flag.", 10, 5),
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
        &json!({"steps": [
            codex_step("Architect: a read-through cache fits."),
            codex_step("Architect: still a read-through cache."),
        ]})
        .to_string(),
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    o.set_env("RATCHET_SERVER_TOKEN", TOKEN);
    let server = o.serve(&[]);
    o.set_env(
        "RATCHET_SERVER_URL",
        format!("http://127.0.0.1:{}", server.port),
    );

    let absolute = o.workspace().join("protocols").join("quick.yaml");
    let absolute = absolute.to_string_lossy().into_owned();
    for (args, json_mode) in [
        (vec!["discuss", "--resume", "abc"], false),
        (vec!["discuss", "--resume", "abc", "--json"], true),
        (vec!["discuss", "   ", "--json"], true),
        (vec!["discuss", "Cache?", "--protocol", &absolute], false),
        (vec!["discuss", "Cache?", "--json"], true),
    ] {
        let step = if json_mode {
            o.ratchet_exact(&args)
        } else {
            o.ratchet(&args)
        };
        assert_eq!(step.exit_code, 1, "{args:?}: {step:?}");
    }

    let text = o.ratchet(&["discuss", "Redis?", "--protocol", "protocols/quick.yaml"]);
    assert_eq!(text.exit_code, 0, "{text:?}");
    assert!(text.stdout.contains("Protocol: quick v2"), "{text:?}");
    let view = o.ratchet_exact(&[
        "discuss",
        "Redis again?",
        "--protocol",
        "protocols/quick.yaml",
        "--json",
    ]);
    assert_eq!(view.exit_code, 0, "{view:?}");
    assert_eq!(parse(&view.stdout)["progress"]["status"], "complete");
    drop(server);
    o.attach("openai_requests", fake.finish());
    o.finish();
}
