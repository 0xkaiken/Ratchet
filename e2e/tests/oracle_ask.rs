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

/// A single harness agent named `agent` with the fake harness as its binary.
fn harness_config(adapter: &str, script: &Path, grant: &str, model: Option<&str>) -> String {
    let model_line = model
        .map(|m| format!("    model: {m}\n"))
        .unwrap_or_default();
    format!(
        "agents:\n  agent:\n    backend: harness\n    adapter: {adapter}\n{model_line}    harness:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      grant: {grant}\n      timeout_seconds: 30\n",
        exe = yaml_path(&fake_harness_path()),
        script = yaml_path(script),
    )
}

fn recorded_argv(record: &Value) -> Vec<String> {
    record["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

fn recorded_env_keys(record: &Value) -> Vec<String> {
    record["env_keys"]
        .as_array()
        .expect("env_keys")
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

#[test]
fn ask_harness_success_claude() {
    let Some(mut o) = Oracle::start("ask_harness_success_claude", Slice::R2) else {
        return;
    };
    let record = o.scratch("record.json");
    let script = write_script(
        &o,
        json!({
            "record": record,
            "stdout": [r#"{"type":"result","subtype":"success","is_error":false,"result":"claude says: {{stdin}}","session_id":"0f8fad5b-d9cb-469f-a165-70867728950e","usage":{"input_tokens":12,"output_tokens":4}}"#],
        }),
    );
    o.write(
        "relay.yaml",
        &harness_config("claude_code", &script, "read_only", None),
    );
    o.set_env("ANTHROPIC_API_KEY", "sk-ant-oracle-key");
    o.set_env("CLAUDE_CODE_OAUTH_TOKEN", "oauth-oracle-token");
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let step = o.relay(&["ask", "agent", "hello claude", "--role", "reviewer"]);
    assert_eq!(step.exit_code, 0, "{step:?}");
    assert!(
        step.stdout.contains("claude says: hello claude"),
        "{step:?}"
    );

    let recorded = read_json(&record);
    let argv = recorded_argv(&recorded);
    for flag in [
        "-p",
        "--output-format",
        "json",
        "--safe-mode",
        "--tools",
        "Read,Grep,Glob",
    ] {
        assert!(argv.iter().any(|a| a == flag), "missing {flag}: {argv:?}");
    }
    let env_keys = recorded_env_keys(&recorded);
    for forbidden in ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"] {
        assert!(
            !env_keys.iter().any(|k| k == forbidden),
            "{forbidden} leaked: {env_keys:?}"
        );
    }
    o.attach("harness_record", recorded);

    let runs = o.ledger().rows("runs");
    assert_eq!(runs[0]["role"], "reviewer");
    assert_eq!(
        runs[0]["model"], "gpt-4o-mini",
        "the default model applies to harness agents too"
    );
    assert_eq!(
        runs[0]["external_session_ref"],
        Value::Null,
        "session refs persist only on opt-in"
    );
    o.finish();
}

#[test]
fn ask_harness_claude_error_envelope() {
    let Some(mut o) = Oracle::start("ask_harness_claude_error_envelope", Slice::R2) else {
        return;
    };
    let script = write_script(
        &o,
        json!({ "stdout": [r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"quota exhausted for token sk-abcdefghijklmnop"}"#] }),
    );
    o.write(
        "relay.yaml",
        &harness_config("claude_code", &script, "read_only", Some("sonnet")),
    );
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let step = o.relay(&["ask", "agent", "hello"]);
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.contains("harness reported failure"), "{step:?}");
    assert!(!step.stdout.contains("sk-abcdefghijklmnop"), "{step:?}");
    o.finish();
}

#[test]
fn ask_harness_success_antigravity() {
    let Some(mut o) = Oracle::start("ask_harness_success_antigravity", Slice::R2) else {
        return;
    };
    let record = o.scratch("record.json");
    let script = write_script(
        &o,
        json!({
            "record": record,
            "stdout": [r#"{"status":"SUCCESS","response":"agy: {{stdin}}","conversation_id":"6ba7b810-9dad-11d1-80b4-00c04fd430c8","usage":{"input_tokens":3}}"#],
        }),
    );
    o.write(
        "relay.yaml",
        &harness_config("antigravity_cli", &script, "read_only", Some("gemini")),
    );
    o.set_env("GOOGLE_GEMINI_BASE_URL", "https://example.invalid");
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let step = o.relay(&["ask", "agent", "plan it"]);
    assert_eq!(step.exit_code, 0, "{step:?}");
    assert!(step.stdout.contains("agy: plan it"), "{step:?}");
    let recorded = read_json(&record);
    let argv = recorded_argv(&recorded);
    assert!(argv.windows(2).any(|w| w == ["--mode", "plan"]), "{argv:?}");
    assert!(
        argv.iter().any(|a| a == "--disable-slash-commands"),
        "{argv:?}"
    );
    assert!(
        !recorded_env_keys(&recorded)
            .iter()
            .any(|k| k == "GOOGLE_GEMINI_BASE_URL")
    );
    o.attach("harness_record", recorded);
    o.finish();
}

#[test]
fn ask_harness_antigravity_write_grant_refused() {
    let Some(mut o) = Oracle::start("ask_harness_antigravity_write_grant_refused", Slice::R2)
    else {
        return;
    };
    let record = o.scratch("record.json");
    let script = write_script(&o, json!({ "record": record, "stdout": [] }));
    o.write(
        "relay.yaml",
        &harness_config("antigravity_cli", &script, "workspace_write", None),
    );
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let step = o.relay(&["ask", "agent", "edit it"]);
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.contains("WORKSPACE_WRITE"), "{step:?}");
    assert!(
        !record.exists(),
        "an unsupported grant must refuse before any spawn"
    );
    assert_eq!(o.ledger().rows("runs")[0]["status"], "failed");
    o.finish();
}

#[test]
fn ask_harness_codex_turn_failed() {
    let Some(mut o) = Oracle::start("ask_harness_codex_turn_failed", Slice::R2) else {
        return;
    };
    let record = o.scratch("record.json");
    let script = write_script(
        &o,
        json!({
            "record": record,
            "stdout": [
                r#"{"type":"thread.started","thread_id":"t"}"#,
                r#"{"type":"turn.failed","error":{"message":"model overloaded"}}"#,
            ],
        }),
    );
    o.write(
        "relay.yaml",
        &harness_config("codex", &script, "workspace_write", None),
    );
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    let step = o.relay(&["ask", "agent", "go"]);
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.contains("model overloaded"), "{step:?}");
    let argv = recorded_argv(&read_json(&record));
    assert!(
        argv.windows(2)
            .any(|w| w == ["--sandbox", "workspace-write"]),
        "{argv:?}"
    );
    assert!(
        argv.windows(2).any(|w| w == ["--model", "gpt-4o-mini"]),
        "{argv:?}"
    );
    o.finish();
}

#[test]
fn ask_harness_executable_missing() {
    let Some(mut o) = Oracle::start("ask_harness_executable_missing", Slice::R2) else {
        return;
    };
    o.write(
        "relay.yaml",
        "agents:\n  agent:\n    backend: harness\n    adapter: codex_cli\n    harness:\n      executable_path: ./no-such-codex\n",
    );
    assert_eq!(o.relay(&["init"]).exit_code, 0);
    let step = o.relay(&["ask", "agent", "go"]);
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.contains("no-such-codex"), "{step:?}");
    assert_eq!(o.ledger().rows("runs")[0]["status"], "failed");
    o.finish();
}

#[test]
fn ask_config_refusals() {
    let Some(mut o) = Oracle::start("ask_config_refusals", Slice::R2) else {
        return;
    };
    // Not initialized yet.
    let uninitialized = o.relay(&["ask", "gpt", "hi"]);
    assert_eq!(uninitialized.exit_code, 1, "{uninitialized:?}");
    assert!(
        uninitialized.stdout.contains("not initialized"),
        "{uninitialized:?}"
    );

    o.write(
        "relay.yaml",
        "agents:\n  mismatch:\n    backend: api\n    adapter: codex_cli\n  unknown:\n    backend: api\n    adapter: nope\n",
    );
    assert_eq!(o.relay(&["init"]).exit_code, 0);
    let mismatch = o.relay(&["ask", "mismatch", "hi"]);
    assert_eq!(mismatch.exit_code, 1, "{mismatch:?}");
    let unknown = o.relay(&["ask", "unknown", "hi"]);
    assert_eq!(unknown.exit_code, 1, "{unknown:?}");
    assert_eq!(
        o.ledger().count("runs"),
        0,
        "refusals happen before any run exists"
    );
    o.finish();
}

#[test]
fn ask_api_provider_failures() {
    let Some(mut o) = Oracle::start("ask_api_provider_failures", Slice::R2) else {
        return;
    };
    let server = FakeOpenAi::start(vec![
        FakeResponse::error(401, r#"{"error":"bad key"}"#),
        FakeResponse::error(429, r#"{"error":"slow down"}"#),
        FakeResponse::error(200, "not json at all"),
        FakeResponse::error(200, r#"{"choices":[]}"#),
    ]);
    o.placeholder(&server.port().to_string(), "<port>");
    o.write("relay.yaml", &api_config(&server.base_url()));
    o.set_env("OPENAI_API_KEY", TEST_KEY);
    assert_eq!(o.relay(&["init"]).exit_code, 0);

    for expected in [
        "(401)",
        "(429)",
        "malformed provider response",
        "no completion content",
    ] {
        let step = o.relay(&["ask", "gpt", "hi"]);
        assert_eq!(step.exit_code, 1, "{step:?}");
        assert!(
            step.stdout.contains(expected),
            "expected {expected}: {step:?}"
        );
    }
    o.attach("openai_requests", server.finish());
    let statuses: Vec<Value> = o
        .ledger()
        .rows("runs")
        .iter()
        .map(|r| r["status"].clone())
        .collect();
    assert_eq!(statuses, vec![json!("failed"); 4]);
    o.finish();
}
