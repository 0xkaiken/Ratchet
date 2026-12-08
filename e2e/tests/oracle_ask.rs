//! `ratchet ask`: one run through the runner family, crash-safe
//! persistence, sanitized failures, runner containment (App. B.1, C.4, C.2).

use std::path::Path;
use std::time::{Duration, Instant};

use ratchet_e2e::{Oracle, Slice, fake_runner_path, wait_until_dead, yaml_path};
use serde_json::{Value, json};

const TEST_KEY: &str = "sk-oracle-test-key";

fn codex_config(script: &Path, timeout_seconds: u32) -> String {
    format!(
        "agents:\n\
         \x20 codex:\n\
         \x20   backend: runner\n\
         \x20   adapter: codex_cli\n\
         \x20   model: oracle-model\n\
         \x20   runner:\n\
         \x20     executable_path: {exe}\n\
         \x20     extra_args: ['--fake-script', {script}]\n\
         \x20     grant: read_only\n\
         \x20     timeout_seconds: {timeout_seconds}\n",
        exe = yaml_path(&fake_runner_path()),
        script = yaml_path(script),
    )
}

fn write_script(o: &Oracle, script: Value) -> std::path::PathBuf {
    let path = o.scratch("script.json");
    std::fs::write(&path, script.to_string()).expect("write fake-runner script");
    path
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).expect("read json")).expect("parse json")
}

#[test]
fn ask_refuses_api_backend() {
    let Some(mut o) = Oracle::start("ask_refuses_api_backend", Slice::R2) else {
        return;
    };
    o.write(
        "ratchet.yaml",
        "agents:\n  gpt:\n    backend: api\n    adapter: openai\n",
    );
    let init = o.ratchet(&["init"]);
    assert_eq!(init.exit_code, 1, "{init:?}");
    assert!(
        init.stdout.contains("Input should be 'runner'"),
        "{init:?}"
    );
    o.finish();
}

#[test]
fn ask_unknown_agent() {
    let Some(mut o) = Oracle::start("ask_unknown_agent", Slice::R2) else {
        return;
    };
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let step = o.ratchet(&["ask", "nobody", "hello"]);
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
fn ask_runner_success_codex() {
    let Some(mut o) = Oracle::start("ask_runner_success_codex", Slice::R2) else {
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
    o.write("ratchet.yaml", &codex_config(&script, 30));
    // Provider keys in Ratchet's environment must never reach a runner child.
    o.set_env("OPENAI_API_KEY", TEST_KEY);
    o.set_env("CODEX_API_KEY", "codex-oracle-key");
    o.set_env("UNRELATED_HOST_VAR", "x");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let step = o.ratchet(&["ask", "codex", "say hi"]);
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
            "{forbidden} leaked into the runner env: {env_keys:?}"
        );
    }
    o.attach("runner_record", recorded);

    let runs = o.ledger().rows("runs");
    assert_eq!(runs[0]["status"], "succeeded");
    assert_eq!(runs[0]["input_size"], 21);
    assert_eq!(runs[0]["adapter_version"], "1.2.3");
    o.finish();
}

#[test]
fn ask_runner_failure_reports_redacted_stderr() {
    let Some(mut o) = Oracle::start("ask_runner_failure_reports_redacted_stderr", Slice::R2) else {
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
    o.write("ratchet.yaml", &codex_config(&script, 30));
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let step = o.ratchet(&["ask", "codex", "hello"]);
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
fn ask_runner_timeout_kills_process_tree() {
    let Some(mut o) = Oracle::start("ask_runner_timeout_kills_process_tree", Slice::R2) else {
        return;
    };
    let pidfile = o.scratch("grandchild.pid");
    let script = write_script(
        &o,
        json!({ "stdout": [], "spawn_grandchild": pidfile, "sleep_ms": 60_000 }),
    );
    o.write("ratchet.yaml", &codex_config(&script, 2));
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let started = Instant::now();
    let step = o.ratchet(&["ask", "codex", "hang"]);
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

/// A single runner agent named `agent` with the fake runner as its binary.
fn runner_config(adapter: &str, script: &Path, grant: &str, model: Option<&str>) -> String {
    let model_line = model
        .map(|m| format!("    model: {m}\n"))
        .unwrap_or_default();
    format!(
        "agents:\n  agent:\n    backend: runner\n    adapter: {adapter}\n{model_line}    runner:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      grant: {grant}\n      timeout_seconds: 30\n",
        exe = yaml_path(&fake_runner_path()),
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
fn ask_runner_success_claude() {
    let Some(mut o) = Oracle::start("ask_runner_success_claude", Slice::R2) else {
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
        "ratchet.yaml",
        &runner_config("claude_code", &script, "read_only", None),
    );
    o.set_env("ANTHROPIC_API_KEY", "sk-ant-oracle-key");
    o.set_env("CLAUDE_CODE_OAUTH_TOKEN", "oauth-oracle-token");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let step = o.ratchet(&["ask", "agent", "hello claude", "--role", "reviewer"]);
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
    o.attach("runner_record", recorded);

    let runs = o.ledger().rows("runs");
    assert_eq!(runs[0]["role"], "reviewer");
    assert_eq!(
        runs[0]["model"],
        Value::Null,
        "when no model is configured, the runner keeps its own default"
    );
    assert_eq!(
        runs[0]["external_session_ref"],
        Value::Null,
        "session refs persist only on opt-in"
    );
    o.finish();
}

#[test]
fn ask_runner_claude_error_envelope() {
    let Some(mut o) = Oracle::start("ask_runner_claude_error_envelope", Slice::R2) else {
        return;
    };
    let script = write_script(
        &o,
        json!({ "stdout": [r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"quota exhausted for token sk-abcdefghijklmnop"}"#] }),
    );
    o.write(
        "ratchet.yaml",
        &runner_config("claude_code", &script, "read_only", Some("sonnet")),
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let step = o.ratchet(&["ask", "agent", "hello"]);
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.contains("runner reported failure"), "{step:?}");
    assert!(!step.stdout.contains("sk-abcdefghijklmnop"), "{step:?}");
    o.finish();
}

#[test]
fn ask_runner_success_antigravity() {
    let Some(mut o) = Oracle::start("ask_runner_success_antigravity", Slice::R2) else {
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
        "ratchet.yaml",
        &runner_config("antigravity_cli", &script, "read_only", Some("gemini")),
    );
    o.set_env("GOOGLE_GEMINI_BASE_URL", "https://example.invalid");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let step = o.ratchet(&["ask", "agent", "plan it"]);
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
    o.attach("runner_record", recorded);
    o.finish();
}

#[test]
fn ask_runner_antigravity_write_grant_refused() {
    let Some(mut o) = Oracle::start("ask_runner_antigravity_write_grant_refused", Slice::R2) else {
        return;
    };
    let record = o.scratch("record.json");
    let script = write_script(&o, json!({ "record": record, "stdout": [] }));
    o.write(
        "ratchet.yaml",
        &runner_config("antigravity_cli", &script, "workspace_write", None),
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let step = o.ratchet(&["ask", "agent", "edit it"]);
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
fn ask_runner_codex_turn_failed() {
    let Some(mut o) = Oracle::start("ask_runner_codex_turn_failed", Slice::R2) else {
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
        "ratchet.yaml",
        &runner_config("codex", &script, "workspace_write", None),
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let step = o.ratchet(&["ask", "agent", "go"]);
    assert_eq!(step.exit_code, 1, "{step:?}");
    assert!(step.stdout.contains("model overloaded"), "{step:?}");
    let argv = recorded_argv(&read_json(&record));
    assert!(
        argv.windows(2)
            .any(|w| w == ["--sandbox", "workspace-write"]),
        "{argv:?}"
    );
    assert!(
        !argv.iter().any(|a| a == "--model"),
        "runner keeps its own default model when none is configured: {argv:?}"
    );
    o.finish();
}

#[test]
fn ask_runner_executable_missing() {
    let Some(mut o) = Oracle::start("ask_runner_executable_missing", Slice::R2) else {
        return;
    };
    o.write(
        "ratchet.yaml",
        "agents:\n  agent:\n    backend: runner\n    adapter: codex_cli\n    runner:\n      executable_path: ./no-such-codex\n",
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    let step = o.ratchet(&["ask", "agent", "go"]);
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
    o.write(
        "ratchet.yaml",
        "agents:\n  codex:\n    backend: runner\n    adapter: codex_cli\n",
    );
    let uninitialized = o.ratchet(&["ask", "codex", "hi"]);
    assert_eq!(uninitialized.exit_code, 1, "{uninitialized:?}");
    assert!(
        uninitialized.stdout.contains("not initialized"),
        "{uninitialized:?}"
    );

    o.write(
        "ratchet.yaml",
        "agents:\n  unknown:\n    backend: runner\n    adapter: nope\n  removed_openai:\n    backend: runner\n    adapter: openai\n",
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    let unknown = o.ratchet(&["ask", "unknown", "hi"]);
    assert_eq!(unknown.exit_code, 1, "{unknown:?}");
    let removed = o.ratchet(&["ask", "removed_openai", "hi"]);
    assert_eq!(removed.exit_code, 1, "{removed:?}");
    assert_eq!(
        o.ledger().count("runs"),
        0,
        "refusals happen before any run exists"
    );
    o.finish();
}
