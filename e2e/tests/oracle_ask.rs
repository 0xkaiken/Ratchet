//! `relay ask`: one run through the API and harness families, crash-safe
//! persistence, sanitized failures, harness containment (App. B.1, C.4, C.2).

use std::path::Path;
use std::time::{Duration, Instant};

use relay_e2e::fake_openai::{FakeOpenAi, FakeResponse};
use relay_e2e::{Oracle, Slice, fake_harness_path, yaml_path};
use serde_json::{Value, json};

const TEST_KEY: &str = "sk-oracle-test-key";

fn api_config(base_url: &str) -> String {
    format!(
        "agents:\n  gpt:\n    backend: api\n    adapter: openai_compatible\n    model: oracle-model\n    base_url: {base_url}\n"
    )
}

fn codex_config(script: &Path, timeout_seconds: u32) -> String {
    format!(
        "agents:\n\
         \x20 codex:\n\
         \x20   backend: harness\n\
         \x20   adapter: codex_cli\n\
         \x20   model: oracle-model\n\
         \x20   harness:\n\
         \x20     executable_path: {exe}\n\
         \x20     extra_args: ['--fake-script', {script}]\n\
         \x20     grant: read_only\n\
         \x20     timeout_seconds: {timeout_seconds}\n",
        exe = yaml_path(&fake_harness_path()),
        script = yaml_path(script),
    )
}

fn write_script(o: &Oracle, script: Value) -> std::path::PathBuf {
    let path = o.scratch("script.json");
    std::fs::write(&path, script.to_string()).expect("write fake-harness script");
    path
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).expect("read json")).expect("parse json")
}

#[test]
fn ask_api_success() {
    let Some(mut o) = Oracle::start("ask_api_success", Slice::R2) else {
        return;
    };
    let server = FakeOpenAi::start(vec![FakeResponse::completion("RELAY_OK", 11, 3)]);
    o.placeholder(&server.port().to_string(), "<port>");
    o.write("relay.yaml", &api_config(&server.base_url()));
    o.set_env("OPENAI_API_KEY", TEST_KEY);
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let step = o.relay(&[
        "ask",
        "gpt",
        "Reply with exactly: RELAY_OK",
        "--model",
        "cli-model",
    ]);
    assert_eq!(step.exit_code, 0, "{step:?}");
    assert!(step.stdout.contains("RELAY_OK"), "{step:?}");

    let requests = server.finish();
    assert_eq!(requests.as_array().map(Vec::len), Some(1));
    assert_eq!(requests[0]["path"], "/v1/chat/completions");
    assert_eq!(requests[0]["authorization"], format!("Bearer {TEST_KEY}"));
    assert_eq!(
        requests[0]["body"]["model"], "cli-model",
        "CLI --model must win over relay.yaml"
    );
    o.attach("openai_requests", requests);

    let ledger = o.ledger();
    let runs = ledger.rows("runs");
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["status"], "succeeded");
    assert_eq!(runs[0]["input_size"], 11);
    assert_eq!(runs[0]["output_size"], 3);
    let kinds: Vec<Value> = ledger
        .rows("artifacts")
        .iter()
        .map(|a| a["kind"].clone())
        .collect();
    assert_eq!(kinds, vec![json!("run_input"), json!("run_output")]);
    assert_eq!(
        ledger.count("messages"),
        0,
        "a one-shot ask is not bus traffic"
    );
    assert_eq!(ledger.count("tasks"), 0);
    o.finish();
}

#[test]
fn ask_api_http_error_is_sanitized() {
    let Some(mut o) = Oracle::start("ask_api_http_error_is_sanitized", Slice::R2) else {
        return;
    };
    let leak = "upstream-secret-body-7f3a";
    let server = FakeOpenAi::start(vec![FakeResponse::error(
        500,
        &format!("{{\"error\":\"{leak}\"}}"),
    )]);
    o.placeholder(&server.port().to_string(), "<port>");
    o.write("relay.yaml", &api_config(&server.base_url()));
    o.set_env("OPENAI_API_KEY", TEST_KEY);
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let step = o.relay(&["ask", "gpt", "hello"]);
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.contains("HTTP 500"), "{step:?}");
    assert!(!step.stdout.contains(leak) && !step.stderr.contains(leak));
    o.attach("openai_requests", server.finish());

    let ledger = o.ledger();
    assert_eq!(ledger.rows("runs")[0]["status"], "failed");
    let dump = ledger.dump().to_string();
    assert!(
        !dump.contains(leak),
        "provider bodies must never be persisted"
    );
    assert!(!dump.contains(TEST_KEY), "keys must never be persisted");
    o.finish();
}

#[test]
fn ask_api_key_missing() {
    let Some(mut o) = Oracle::start("ask_api_key_missing", Slice::R2) else {
        return;
    };
    let server = FakeOpenAi::start(vec![]);
    o.placeholder(&server.port().to_string(), "<port>");
    o.write("relay.yaml", &api_config(&server.base_url()));
    o.remove_env("OPENAI_API_KEY");
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let step = o.relay(&["ask", "gpt", "hello"]);
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.contains("OPENAI_API_KEY"), "{step:?}");
    let requests = server.finish();
    assert_eq!(requests, json!([]), "no request may leave without a key");
    o.finish();
}

#[test]
fn ask_unknown_agent() {
    let Some(mut o) = Oracle::start("ask_unknown_agent", Slice::R2) else {
        return;
    };
    o.write("relay.yaml", &api_config("http://127.0.0.1:9/v1"));
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let step = o.relay(&["ask", "nobody", "hello"]);
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.contains("nobody"), "{step:?}");
    assert_eq!(
        o.ledger().count("runs"),
        0,
        "config refusals happen before any run exists"
    );
    o.finish();
}

#[test]
fn ask_harness_success_codex() {
    let Some(mut o) = Oracle::start("ask_harness_success_codex", Slice::R2) else {
        return;
    };
    let record = o.scratch("record.json");
    let script = write_script(
        &o,
        json!({
            "record": record,
            "stdout": [
                r#"{"type":"thread.started","thread_id":"thread-oracle"}"#,
                r#"{"type":"turn.started"}"#,
                r#"{"type":"item.completed","item":{"id":"item_0","type":"command_execution","command":"ls"}}"#,
                r#"{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"echo: {{stdin}}"}}"#,
                r#"{"type":"turn.completed","usage":{"input_tokens":21,"output_tokens":5}}"#,
            ],
        }),
    );
    o.write("relay.yaml", &codex_config(&script, 30));
    // Provider keys in Relay's environment must never reach a harness child.
    o.set_env("OPENAI_API_KEY", TEST_KEY);
    o.set_env("CODEX_API_KEY", "codex-oracle-key");
    o.set_env("UNRELATED_HOST_VAR", "x");
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let step = o.relay(&["ask", "codex", "say hi"]);
    assert_eq!(step.exit_code, 0, "{step:?}");
    assert!(step.stdout.contains("echo: say hi"), "{step:?}");

    let recorded = read_json(&record);
    assert_eq!(recorded["stdin"], "say hi", "the prompt travels over stdin");
    let argv: Vec<&str> = recorded["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        !argv.contains(&"say hi"),
        "the prompt must never ride argv: {argv:?}"
    );
    assert!(
        argv.windows(2).any(|w| w == ["--sandbox", "read-only"]),
        "{argv:?}"
    );
    let env_keys: Vec<&str> = recorded["env_keys"]
        .as_array()
        .expect("env")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for forbidden in ["OPENAI_API_KEY", "CODEX_API_KEY", "UNRELATED_HOST_VAR"] {
        assert!(
            !env_keys.contains(&forbidden),
            "{forbidden} leaked into the harness env: {env_keys:?}"
        );
    }
    o.attach("harness_record", recorded);

    let runs = o.ledger().rows("runs");
    assert_eq!(runs[0]["status"], "succeeded");
    assert_eq!(runs[0]["input_size"], 21);
    assert_eq!(runs[0]["adapter_version"], "1.2.3");
    o.finish();
}

#[test]
fn ask_harness_failure_reports_redacted_stderr() {
    let Some(mut o) = Oracle::start("ask_harness_failure_reports_redacted_stderr", Slice::R2)
    else {
        return;
    };
    let script = write_script(
        &o,
        json!({
            "stdout": [],
            "stderr": "fatal: upstream refused\nAuthorization: Bearer sk-live-should-be-redacted-123456\n",
            "exit_code": 3,
        }),
    );
    o.write("relay.yaml", &codex_config(&script, 30));
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let step = o.relay(&["ask", "codex", "hello"]);
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.contains("exit=3"), "{step:?}");
    let dump = o.ledger().dump().to_string();
    assert!(
        !dump.contains("sk-live-should-be-redacted-123456"),
        "credential-shaped stderr must be redacted"
    );
    assert!(!step.stdout.contains("sk-live-should-be-redacted-123456"));
    o.finish();
}

#[test]
fn ask_harness_timeout_kills_process_tree() {
    let Some(mut o) = Oracle::start("ask_harness_timeout_kills_process_tree", Slice::R2) else {
        return;
    };
    let pidfile = o.scratch("grandchild.pid");
    let script = write_script(
        &o,
        json!({ "stdout": [], "spawn_grandchild": pidfile, "sleep_ms": 60_000 }),
    );
    o.write("relay.yaml", &codex_config(&script, 2));
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let started = Instant::now();
    let step = o.relay(&["ask", "codex", "hang"]);
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.contains("deadline"), "{step:?}");
    assert!(
        started.elapsed() < Duration::from_secs(40),
        "the deadline must be enforced"
    );

    let pid: u32 = std::fs::read_to_string(&pidfile)
        .expect("grandchild pidfile")
        .trim()
        .parse()
        .expect("pid");
    assert!(
        wait_until_dead(pid, Duration::from_secs(10)),
        "grandchild {pid} survived the timeout"
    );
    assert_eq!(o.ledger().rows("runs")[0]["status"], "failed");
    o.finish();
}

fn wait_until_dead(pid: u32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if !process_alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    !process_alive(pid)
}

fn process_alive(pid: u32) -> bool {
    if cfg!(windows) {
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .expect("run tasklist");
        String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\""))
    } else {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}
