//! In-build micro-interactions (SPEC §27 P6.4; App. D.4–D.9): a stage run
//! ending its output with a `ratchet.stage_signal.v1` object is persisted as a
//! task-scoped bus message, delivered to the role's agent, answered with a
//! canonical reply, and resumed as a same-attempt continuation. Planner
//! decisions promote into `Decision` records and may supersede the plan;
//! stalled exchanges leave durable escalations and park the build.

use std::path::{Path, PathBuf};

use ratchet_e2e::scripts::{codex_edit, codex_step, failing_step, plan_step, review_pass, signal};
use ratchet_e2e::{Oracle, Slice, fake_runner_path, yaml_path};
use serde_json::{Map, Value, json};

type Row = Map<String, Value>;

fn write_script(o: &Oracle, name: &str, steps: Vec<Value>) -> PathBuf {
    let path = o.scratch(name);
    std::fs::write(&path, json!({ "steps": steps }).to_string()).expect("write script");
    path
}

/// `codex` implements and reviews; `pl` answers as the planner role when
/// `roles` binds it.
fn config(codex: &Path, planner: &Path, roles: bool) -> String {
    let exe = yaml_path(&fake_runner_path());
    let agent = |name: &str, script: &Path, grant: &str| {
        format!(
            "  {name}:\n    backend: runner\n    adapter: codex_cli\n    runner:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      grant: {grant}\n      timeout_seconds: 30\n",
            script = yaml_path(script),
        )
    };
    let mut text = format!(
        "agents:\n{}{}verification:\n  program: {exe}\n  args: ['--fake-check', 'hello.txt', 'hello']\n  timeout_seconds: 30\n",
        agent("codex", codex, "workspace_write"),
        agent("pl", planner, "read_only"),
    );
    if roles {
        text.push_str("roles:\n  planner: pl\n");
    }
    text
}

struct Scripts {
    codex: PathBuf,
    planner: PathBuf,
}

/// A committed git workspace with an initialized ledger.
fn prepared(o: &mut Oracle, codex: Vec<Value>, planner: Vec<Value>, roles: bool) -> Scripts {
    let scripts = Scripts {
        codex: write_script(o, "codex.json", codex),
        planner: write_script(o, "planner.json", planner),
    };
    o.write(".gitignore", ".ratchet/\n");
    o.write("README.md", "# demo\n");
    o.write(
        "ratchet.yaml",
        &config(&scripts.codex, &scripts.planner, roles),
    );
    o.git_commit_all("initial");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    scripts
}

fn task_state(o: &Oracle) -> String {
    o.ledger().rows("tasks")[0]["state"]
        .as_str()
        .expect("state")
        .to_owned()
}

fn task_id(o: &Oracle) -> String {
    o.ledger().rows("tasks")[0]["id"]
        .as_str()
        .expect("id")
        .to_owned()
}

fn run_inputs(o: &Oracle) -> Vec<String> {
    o.ledger()
        .rows("artifacts")
        .iter()
        .filter(|a| a["kind"] == "run_input")
        .filter_map(|a| a["content"].as_str().map(str::to_owned))
        .collect()
}

fn reports_with(o: &Oracle, schema: &str) -> Vec<Row> {
    o.ledger()
        .rows("artifacts")
        .into_iter()
        .filter(|a| a["content"].as_str().is_some_and(|c| c.contains(schema)))
        .collect()
}

#[test]
fn signal_clarification_answered() {
    let Some(mut o) = Oracle::start("signal_clarification_answered", Slice::R4) else {
        return;
    };
    prepared(
        &mut o,
        vec![
            plan_step(),
            codex_step(&signal(
                "clarification_request",
                "planner",
                "Which greeting should hello.txt contain?",
            )),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            review_pass(),
        ],
        vec![codex_step("Use the greeting 'hello world'.")],
        true,
    );
    let build = o.ratchet(&[
        "build",
        "Create hello.txt with a greeting",
        "--agent",
        "codex",
    ]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(task_state(&o), "approval_required");

    let ledger = o.ledger();
    let messages = ledger.rows("messages");
    assert_eq!(messages.len(), 2, "signal + canonical reply");
    assert_eq!(messages[0]["type"], "clarification_request");
    assert_eq!(messages[0]["recipient"], "pl");
    assert_eq!(messages[0]["recipient_role"], "planner");
    assert_eq!(messages[0]["blocking"], 1);
    assert_eq!(messages[1]["type"], "clarification_response");
    assert_eq!(messages[1]["reply_to_id"], messages[0]["id"]);
    let inputs = run_inputs(&o);
    assert!(
        inputs.iter().any(|p| p.contains("COMMUNICATION SIGNALS:")),
        "the implement prompt advertises deliverable signals"
    );
    assert!(
        inputs.iter().any(|p| p.contains("STAGE EXCHANGE HISTORY")
            && p.contains("Use the greeting 'hello world'.")),
        "the continuation carries the exchange"
    );
    assert!(
        inputs
            .iter()
            .any(|p| p.starts_with("You received a message via the Ratchet conversation bus.")),
        "the planner receives the D15 envelope"
    );

    let id = task_id(&o);
    // Artifact panels carry single-line canonical JSON; a width that never
    // folds keeps random ids whole for normalization.
    o.set_env("COLUMNS", "5000");
    assert_eq!(o.ratchet(&["inspect", &id[..8]]).exit_code, 0);
    o.set_env("COLUMNS", "200");
    assert_eq!(o.ratchet_exact(&["inspect", &id, "--json"]).exit_code, 0);
    assert_eq!(o.ratchet(&["history"]).exit_code, 0);
    o.finish();
}

#[test]
fn signal_challenge_supersedes_plan() {
    let Some(mut o) = Oracle::start("signal_challenge_supersedes_plan", Slice::R4) else {
        return;
    };
    let decision = json!({
        "schema_version": "ratchet.planner_decision.v1",
        "outcome": "accept",
        "plan_effect": "supersede",
        "statement": "Greet politely.",
        "rationale": "The reviewer is right.",
        "revised_plan": "## Goal\nGreet politely.\n## Steps\n1. Write hello.txt\n## Files\nhello.txt\n## Verification\nhello.txt contains hello",
        "references": []
    });
    prepared(
        &mut o,
        vec![
            plan_step(),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            codex_step(&signal(
                "challenge",
                "planner",
                "The plan never asks for politeness.",
            )),
            review_pass(),
        ],
        vec![codex_step(&decision.to_string())],
        true,
    );
    let build = o.ratchet(&["build", "Create hello.txt", "--agent", "codex"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(task_state(&o), "approval_required");

    let ledger = o.ledger();
    let decisions = ledger.rows("decisions");
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0]["status"], "accepted");
    assert_eq!(decisions[0]["proposed_by"], "codex");
    assert_eq!(decisions[0]["accepted_by"], "pl");
    let plans: Vec<Row> = ledger
        .rows("artifacts")
        .into_iter()
        .filter(|a| a["kind"] == "plan")
        .collect();
    assert_eq!(plans.len(), 2, "the revised plan supersedes the root");
    assert_eq!(reports_with(&o, "ratchet.plan_revision.v1").len(), 1);
    let challenge = ledger
        .rows("messages")
        .into_iter()
        .find(|m| m["type"] == "challenge")
        .expect("challenge message");
    let body = challenge["content"].as_str().unwrap_or_default();
    assert!(body.contains("CURRENT CANONICAL PLAN"), "{body}");
    assert!(body.contains("ratchet.planner_decision.v1"), "{body}");
    assert!(
        run_inputs(&o)
            .iter()
            .any(|p| p.contains("Greet politely.") && p.contains("You are the reviewer.")),
        "the continued review assesses the revised plan"
    );
    o.finish();
}

#[test]
fn signal_proposal_rejected_keeps_plan() {
    let Some(mut o) = Oracle::start("signal_proposal_rejected_keeps_plan", Slice::R4) else {
        return;
    };
    let decision = json!({
        "schema_version": "ratchet.planner_decision.v1",
        "outcome": "reject",
        "plan_effect": "unchanged",
        "statement": "Keep the plain greeting.",
        "references": []
    });
    prepared(
        &mut o,
        vec![
            plan_step(),
            codex_step(&signal(
                "proposal",
                "planner",
                "Write the greeting in French instead.",
            )),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            review_pass(),
        ],
        vec![codex_step(&decision.to_string())],
        true,
    );
    let build = o.ratchet(&["build", "Create hello.txt", "--agent", "codex"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(task_state(&o), "approval_required");
    let decisions = o.ledger().rows("decisions");
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0]["status"], "rejected");
    assert!(decisions[0]["accepted_by"].is_null());
    let plans = o
        .ledger()
        .rows("artifacts")
        .into_iter()
        .filter(|a| a["kind"] == "plan")
        .count();
    assert_eq!(plans, 1, "a rejected decision never moves the plan");
    o.finish();
}

#[test]
fn signal_policy_refusals_escalate() {
    let Some(mut o) = Oracle::start("signal_policy_refusals_escalate", Slice::R4) else {
        return;
    };
    let scripts = prepared(
        &mut o,
        vec![
            plan_step(),
            codex_step(&signal(
                "clarification_request",
                "planner",
                "Which greeting?",
            )),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            review_pass(),
        ],
        vec![codex_step("Say hello world.")],
        true,
    );
    let base = config(&scripts.codex, &scripts.planner, true);
    o.write(
        "ratchet.yaml",
        &format!(
            "{base}communication:\n  budgets: {{max_agent_turns: 16, max_blocking_messages: 0}}\n"
        ),
    );
    o.git_commit_all("no blocking budget");
    let build = o.ratchet(&["build", "Create hello.txt", "--agent", "codex"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    let advertised: Vec<String> = run_inputs(&o)
        .into_iter()
        .filter(|p| p.contains("COMMUNICATION SIGNALS:"))
        .collect();
    assert!(
        advertised
            .iter()
            .all(|p| !p.contains("\"clarification_request\" to") && p.contains("\"note\" to")),
        "an exhausted blocking budget advertises only non-blocking signals"
    );
    assert_eq!(reports_with(&o, "\"budget_exhausted\"").len(), 1);
    assert_eq!(
        o.ledger().count("messages"),
        0,
        "a refused send persists nothing"
    );

    o.write(
        "ratchet.yaml",
        &format!(
            "{base}communication:\n  edges:\n    - {{from: reviewer, to: planner, types: [challenge], blocking: true}}\n"
        ),
    );
    let denied = o.ratchet(&["continue"]);
    assert_eq!(denied.exit_code, 0, "{denied:?}");
    assert_eq!(reports_with(&o, "\"policy_refused\"").len(), 1);

    o.write("ratchet.yaml", &base);
    let resumed = o.ratchet(&["continue"]);
    assert_eq!(resumed.exit_code, 0, "{resumed:?}");
    assert_eq!(task_state(&o), "approval_required");
    o.finish();
}

#[test]
fn signal_note_is_best_effort() {
    let Some(mut o) = Oracle::start("signal_note_is_best_effort", Slice::R4) else {
        return;
    };
    let mut note = codex_step(&signal(
        "note",
        "planner",
        "hello.txt now exists; consider a test.",
    ));
    note["write_files"] = json!({"hello.txt": "hello world\n"});
    prepared(&mut o, vec![plan_step(), note, review_pass()], vec![], true);
    let build = o.ratchet(&["build", "Create hello.txt", "--agent", "codex"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(task_state(&o), "approval_required");
    let messages = o.ledger().rows("messages");
    assert_eq!(messages.len(), 1, "a note is recorded, never delivered");
    assert_eq!(messages[0]["type"], "note");
    assert_eq!(messages[0]["blocking"], 0);
    assert_eq!(o.ledger().count("decisions"), 0);
    o.finish();
}

#[test]
fn signal_invalid_parks_then_continue() {
    let Some(mut o) = Oracle::start("signal_invalid_parks_then_continue", Slice::R4) else {
        return;
    };
    prepared(
        &mut o,
        vec![
            plan_step(),
            codex_step(r#"{"schema_version": "ratchet.stage_signal.v1", "kind": "shout"}"#),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            review_pass(),
        ],
        vec![],
        true,
    );
    let build = o.ratchet(&["build", "Create hello.txt", "--agent", "codex"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert!(build.stdout.contains("communication_blocked"), "{build:?}");
    assert!(build.stdout.contains("communication record"), "{build:?}");
    assert_eq!(task_state(&o), "implementing");
    assert_eq!(
        reports_with(&o, "ratchet.build.signal.invalid.v1").len(),
        1,
        "the invalid signal leaves a diagnostic"
    );

    let resumed = o.ratchet(&["continue"]);
    assert_eq!(resumed.exit_code, 0, "{resumed:?}");
    assert_eq!(task_state(&o), "approval_required");
    o.finish();
}

#[test]
fn signal_unresolved_role_escalates_until_bound() {
    let Some(mut o) = Oracle::start("signal_unresolved_role_escalates_until_bound", Slice::R4)
    else {
        return;
    };
    let scripts = prepared(
        &mut o,
        vec![
            plan_step(),
            codex_step(&signal(
                "clarification_request",
                "planner",
                "Which greeting?",
            )),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            review_pass(),
        ],
        vec![codex_step("Say hello world.")],
        false,
    );
    let build = o.ratchet(&["build", "Create hello.txt", "--agent", "codex"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert!(build.stdout.contains("communication_blocked"), "{build:?}");
    assert_eq!(reports_with(&o, "unresolved_role").len(), 1);

    let again = o.ratchet(&["continue"]);
    assert_eq!(again.exit_code, 0, "{again:?}");
    assert_eq!(
        reports_with(&o, "unresolved_role").len(),
        1,
        "a repeated escalation is deduplicated"
    );

    o.write(
        "ratchet.yaml",
        &config(&scripts.codex, &scripts.planner, true),
    );
    let resumed = o.ratchet(&["continue"]);
    assert_eq!(resumed.exit_code, 0, "{resumed:?}");
    assert_eq!(task_state(&o), "approval_required");
    assert_eq!(o.ledger().count("messages"), 2);
    o.finish();
}

#[test]
fn signal_delivery_failure_then_retry() {
    let Some(mut o) = Oracle::start("signal_delivery_failure_then_retry", Slice::R4) else {
        return;
    };
    prepared(
        &mut o,
        vec![
            plan_step(),
            codex_step(&signal(
                "clarification_request",
                "planner",
                "Which greeting?",
            )),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            review_pass(),
        ],
        vec![failing_step(), codex_step("Say hello world.")],
        true,
    );
    let build = o.ratchet(&["build", "Create hello.txt", "--agent", "codex"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert!(build.stdout.contains("communication_blocked"), "{build:?}");
    assert_eq!(reports_with(&o, "delivery_failed").len(), 1);

    let resumed = o.ratchet(&["continue"]);
    assert_eq!(resumed.exit_code, 0, "{resumed:?}");
    assert_eq!(task_state(&o), "approval_required");
    let messages = o.ledger().rows("messages");
    assert_eq!(messages.len(), 3, "failed signal, its retry, and the reply");
    let retry_ref = format!("message:{}", messages[0]["id"].as_str().unwrap_or_default());
    assert!(
        messages[1]["references_json"]
            .as_str()
            .is_some_and(|r| r.contains(&retry_ref)),
        "the retry references the message it supersedes"
    );
    o.finish();
}
