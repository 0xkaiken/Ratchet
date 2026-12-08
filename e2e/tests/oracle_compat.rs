//! Compatibility checks: ledger idempotency and legacy `harness` config
//! aliases (`backend: harness` + `harness:` block) accepted alongside the
//! canonical `runner` terminology.

use ratchet_e2e::scripts::{codex_edit, codex_step, plan_step, review_pass};
use ratchet_e2e::{Oracle, Slice, fake_runner};
use serde_json::json;

#[test]
fn ledger_init_and_status_are_idempotent() {
    let Some(mut o) = Oracle::native("ledger_init_and_status_are_idempotent", Slice::R1) else {
        return;
    };
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    let before = o.ledger().dump();

    let status = o.ratchet(&["status"]);
    assert_eq!(status.exit_code, 0, "{status:?}");
    assert!(status.stdout.contains("Ratchet status"), "{status:?}");
    assert_eq!(
        o.ledger().dump(),
        before,
        "status must not change a current ledger"
    );

    let init = o.ratchet(&["init"]);
    assert_eq!(init.exit_code, 0, "{init:?}");
    assert_eq!(
        o.ledger().dump(),
        before,
        "re-init must reuse the workspace row untouched"
    );
    o.finish();
}

#[test]
fn legacy_harness_config_alias_runs_ask_and_build() {
    let Some(mut o) = Oracle::native("legacy_harness_config_alias_runs_ask_and_build", Slice::R3)
    else {
        return;
    };
    let script = o.scratch("legacy-script.json");
    std::fs::write(
        &script,
        serde_json::to_string_pretty(&json!({
            "steps": [
                codex_step("Legacy alias works."),
                plan_step(),
                codex_edit("Wrote hello.", &[("hello.txt", "hello\n")]),
                review_pass(),
            ]
        }))
        .expect("serialize script"),
    )
    .expect("write script");

    let runner_exe = fake_runner();
    let config = format!(
        "agents:\n\
         \x20 codex:\n\
         \x20   backend: harness\n\
         \x20   adapter: codex_cli\n\
         \x20   harness:\n\
         \x20     executable_path: {exe}\n\
         \x20     extra_args: [\"--fake-script\", {script}]\n\
         \x20     grant: workspace_write\n\
         roles:\n\
         \x20 planner: codex\n\
         \x20 implementer: codex\n\
         \x20 reviewer: codex\n\
         verification:\n\
         \x20 program: {exe}\n\
         \x20 args: [\"--fake-check\", \"hello.txt\", \"hello\"]\n",
        exe = serde_json::to_string(&runner_exe).expect("quote exe"),
        script = serde_json::to_string(&script.to_string_lossy()).expect("quote script"),
    );
    o.write("ratchet.yaml", &config);
    o.git_commit_all("seed");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let status = o.ratchet(&["status"]);
    assert_eq!(status.exit_code, 0, "{status:?}");
    assert!(status.stdout.contains("runner"), "{status:?}");
    assert!(status.stdout.contains("runner-owned auth"), "{status:?}");

    let ask = o.ratchet(&["ask", "codex", "Say hello"]);
    assert_eq!(ask.exit_code, 0, "{ask:?}");
    assert!(ask.stdout.contains("Legacy alias works."), "{ask:?}");

    let build = o.ratchet(&["build", "Write hello.txt"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(
        std::fs::read_to_string(o.workspace().join("hello.txt")).expect("hello.txt"),
        "hello\n"
    );
    o.finish();
}
