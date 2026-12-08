//! `ratchet build` / `continue` / `approve` and `status` task panels: the
//! deterministic task lifecycle, evidence-gated transitions, Ratchet-owned
//! verification, the structured review contract, the bounded fix loop and
//! resume (SPEC §6, §27 P3/P6, App. A.1/A.3).

use std::path::{Path, PathBuf};

use ratchet_e2e::scripts::{codex_edit, codex_step, plan_step, review_findings, review_pass};
use ratchet_e2e::{Oracle, Slice, fake_runner_path, sha256_hex, yaml_path};
use serde_json::{Value, json};

struct Build {
    grant: &'static str,
    verification: Option<(&'static str, &'static str)>,
    extra: &'static str,
}

impl Default for Build {
    fn default() -> Build {
        Build {
            grant: "workspace_write",
            verification: Some(("hello.txt", "hello")),
            extra: "",
        }
    }
}

fn write_script(o: &Oracle, steps: Vec<Value>) -> PathBuf {
    let path = o.scratch("script.json");
    std::fs::write(&path, json!({ "steps": steps }).to_string()).expect("write script");
    path
}

fn config(script: &Path, build: &Build) -> String {
    let exe = yaml_path(&fake_runner_path());
    let mut text = format!(
        "agents:\n  codex:\n    backend: runner\n    adapter: codex_cli\n    runner:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      grant: {grant}\n      timeout_seconds: 30\n",
        script = yaml_path(script),
        grant = build.grant,
    );
    if let Some((file, needle)) = build.verification {
        text.push_str(&format!(
            "verification:\n  program: {exe}\n  args: ['--fake-check', '{file}', '{needle}']\n  timeout_seconds: 30\n"
        ));
    }
    text.push_str(build.extra);
    text
}

/// A committed git workspace with an initialized ledger.
fn prepared(o: &mut Oracle, steps: Vec<Value>, build: &Build) -> PathBuf {
    let script = write_script(o, steps);
    o.write(".gitignore", ".ratchet/\n");
    o.write("README.md", "# demo\n");
    o.write("ratchet.yaml", &config(&script, build));
    o.git_commit_all("initial");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    script
}

fn only_task_id(o: &Oracle) -> String {
    let tasks = o.ledger().rows("tasks");
    assert_eq!(tasks.len(), 1, "expected exactly one task");
    tasks[0]["id"].as_str().expect("task id").to_owned()
}

fn task_state(o: &Oracle) -> String {
    o.ledger().rows("tasks")[0]["state"]
        .as_str()
        .expect("state")
        .to_owned()
}

/// Every canonical review record and fix packet must pin the SHA-256 of the
/// exact persisted bytes it names (digests are normalized in artifacts, so
/// they are verified here instead).
fn assert_pinned_digests(o: &Oracle) {
    let ledger = o.ledger();
    let artifacts = ledger.rows("artifacts");
    let content_of = |id: &str| -> String {
        artifacts
            .iter()
            .find(|a| a["id"] == id)
            .and_then(|a| a["content"].as_str())
            .unwrap_or_else(|| panic!("artifact {id} missing"))
            .to_owned()
    };
    for artifact in &artifacts {
        let kind = artifact["kind"].as_str().unwrap_or_default();
        if kind != "review_finding" && kind != "fix_packet" {
            continue;
        }
        let record: Value =
            serde_json::from_str(artifact["content"].as_str().expect("content")).expect("json");
        let subject = &record["sources"]["subject"];
        for (id_field, digest_field) in [
            ("plan_artifact_id", "plan_digest"),
            ("diff_artifact_id", "diff_digest"),
            ("test_result_artifact_id", "test_result_digest"),
        ] {
            let id = subject[id_field].as_str().expect("id");
            assert_eq!(
                subject[digest_field],
                sha256_hex(&content_of(id)),
                "{digest_field}"
            );
        }
        let output_id = record["sources"]["review_output_artifact_id"]
            .as_str()
            .expect("id");
        assert_eq!(
            record["sources"]["review_output_digest"],
            sha256_hex(&content_of(output_id))
        );
        if kind == "fix_packet" {
            let review_id = record["review_artifact_id"].as_str().expect("id");
            assert_eq!(record["review_digest"], sha256_hex(&content_of(review_id)));
        }
    }
}

/// The durable baseline manifest and its ledger pin.
fn capture_baseline(o: &mut Oracle, task_id: &str) {
    let manifest_rel = format!(".ratchet/baselines/{task_id}/manifest.json");
    let manifest = std::fs::read_to_string(o.workspace().join(&manifest_rel)).expect("manifest");
    let pinned = o.ledger().rows("artifacts").into_iter().any(|a| {
        a["content"].as_str().is_some_and(|c| {
            c.contains("ratchet.build.baseline.v1") && c.contains(&sha256_hex(&manifest))
        })
    });
    assert!(pinned, "the ledger pin must carry the manifest's digest");
    // Blobs are content-addressed: every manifest entry names an existing
    // blob whose bytes hash to its name, and each blob is the file's content.
    let parsed: Value = serde_json::from_str(&manifest).expect("manifest json");
    let blobs = o
        .workspace()
        .join(".ratchet")
        .join("baselines")
        .join(task_id)
        .join("blobs");
    for (path, digest) in parsed["files"].as_object().expect("files") {
        let digest = digest.as_str().expect("digest");
        let blob = std::fs::read(blobs.join(digest)).expect("blob exists");
        let blob_text = String::from_utf8(blob).expect("utf-8 blob");
        assert_eq!(sha256_hex(&blob_text), digest, "blob for {path}");
    }
    o.capture_files(&[&manifest_rel]);
}

#[test]
fn build_gated_pass_then_approve() {
    let Some(mut o) = Oracle::start("build_gated_pass_then_approve", Slice::R3) else {
        return;
    };
    prepared(
        &mut o,
        vec![
            plan_step(),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            review_pass(),
        ],
        &Build::default(),
    );

    let build = o.ratchet(&["build", "Create hello.txt with a greeting"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(task_state(&o), "approval_required");
    let task_id = only_task_id(&o);
    assert!(
        build.stdout.contains(&format!("ratchet approve {task_id}")),
        "{build:?}"
    );

    let status = o.ratchet(&["status"]);
    assert_eq!(status.exit_code, 0, "{status:?}");
    assert!(status.stdout.contains("approval_required"), "{status:?}");

    let approve = o.ratchet(&["approve", &task_id, "--by", "utku"]);
    assert_eq!(approve.exit_code, 0, "{approve:?}");
    assert_eq!(task_state(&o), "done");
    let evidence = o.ledger().rows("evidence_records");
    assert!(
        evidence
            .iter()
            .any(|e| e["kind"] == "approval_granted" && e["produced_by"] == "human:utku")
    );

    let again = o.ratchet(&["approve", &task_id, "--by", "utku"]);
    assert_eq!(
        again.exit_code, 1,
        "a done task cannot be approved twice: {again:?}"
    );
    assert_eq!(o.ratchet(&["status"]).exit_code, 0);

    assert_pinned_digests(&o);
    capture_baseline(&mut o, &task_id);
    o.finish();
}

#[test]
fn build_direct_pass() {
    let Some(mut o) = Oracle::start("build_direct_pass", Slice::R3) else {
        return;
    };
    prepared(
        &mut o,
        vec![
            plan_step(),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            review_pass(),
        ],
        &Build {
            extra: "approval:\n  mode: direct\n",
            ..Build::default()
        },
    );
    let build = o.ratchet(&["build", "Create hello.txt"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(task_state(&o), "done");
    assert_eq!(
        o.ledger().count("approvals"),
        0,
        "direct mode opens no approval gate"
    );
    assert_pinned_digests(&o);
    o.finish();
}

#[test]
fn build_review_findings_then_fix() {
    let Some(mut o) = Oracle::start("build_review_findings_then_fix", Slice::R3) else {
        return;
    };
    prepared(
        &mut o,
        vec![
            plan_step(),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            review_findings(),
            codex_edit("made it polite", &[("hello.txt", "hello world, please\n")]),
            review_pass(),
        ],
        &Build::default(),
    );
    let build = o.ratchet(&["build", "Create a polite hello.txt"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(task_state(&o), "approval_required");
    let ledger = o.ledger();
    let kinds: Vec<Value> = ledger
        .rows("artifacts")
        .iter()
        .map(|a| a["kind"].clone())
        .collect();
    assert!(kinds.contains(&json!("fix_packet")), "{kinds:?}");
    let inputs: Vec<String> = ledger
        .rows("artifacts")
        .iter()
        .filter(|a| a["kind"] == "run_input")
        .filter_map(|a| a["content"].as_str().map(str::to_owned))
        .collect();
    assert!(
        inputs
            .iter()
            .any(|p| p.contains("FIX PACKET (ratchet.fix_packet.v1)")),
        "the fix prompt carries the packet"
    );
    assert_pinned_digests(&o);
    o.finish();
}

#[test]
fn build_verification_fail_then_fix() {
    let Some(mut o) = Oracle::start("build_verification_fail_then_fix", Slice::R3) else {
        return;
    };
    prepared(
        &mut o,
        vec![
            plan_step(),
            codex_edit("wrote greeting", &[("hello.txt", "hi there\n")]),
            codex_edit("fixed greeting", &[("hello.txt", "hello there\n")]),
            review_pass(),
        ],
        &Build::default(),
    );
    let build = o.ratchet(&["build", "Create hello.txt"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(task_state(&o), "approval_required");
    let tool_runs = o.ledger().rows("tool_runs");
    let statuses: Vec<Value> = tool_runs.iter().map(|t| t["status"].clone()).collect();
    assert_eq!(statuses, vec![json!("failed"), json!("succeeded")]);
    o.finish();
}

#[test]
fn build_budget_exhausted_then_continue_refused() {
    let Some(mut o) = Oracle::start("build_budget_exhausted_then_continue_refused", Slice::R3)
    else {
        return;
    };
    prepared(
        &mut o,
        vec![
            plan_step(),
            codex_edit("attempt 1", &[("hello.txt", "nope\n")]),
            codex_edit("attempt 2", &[("hello.txt", "still nope\n")]),
        ],
        &Build {
            extra: "budget:\n  max_fix_loops: 1\n",
            ..Build::default()
        },
    );
    let build = o.ratchet(&["build", "Create hello.txt"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert!(build.stdout.contains("budget_exhausted"), "{build:?}");
    assert_eq!(task_state(&o), "implementing");
    assert!(o.ledger().rows("artifacts").iter().any(|a| {
        a["content"]
            .as_str()
            .is_some_and(|c| c.contains("ratchet.build.loop.v1") && c.contains("budget_exhausted"))
    }));

    let resumed = o.ratchet(&["continue"]);
    assert_eq!(resumed.exit_code, 1, "{resumed:?}");
    assert!(
        resumed.stdout.contains("fix budget exhausted"),
        "{resumed:?}"
    );
    o.finish();
}

#[test]
fn build_without_change_parks() {
    let Some(mut o) = Oracle::start("build_without_change_parks", Slice::R3) else {
        return;
    };
    prepared(
        &mut o,
        vec![plan_step(), codex_step("I changed nothing")],
        &Build::default(),
    );
    let build = o.ratchet(&["build", "Create hello.txt"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(
        task_state(&o),
        "implementing",
        "a claim never closes a task"
    );
    assert!(build.stdout.contains("no_blocking_input"), "{build:?}");
    assert_eq!(o.ratchet(&["status"]).exit_code, 0);
    o.finish();
}

#[test]
fn build_invalid_review_then_continue() {
    let Some(mut o) = Oracle::start("build_invalid_review_then_continue", Slice::R3) else {
        return;
    };
    prepared(
        &mut o,
        vec![
            plan_step(),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            codex_step("Looks good to me!"),
            review_pass(),
        ],
        &Build::default(),
    );
    let build = o.ratchet(&["build", "Create hello.txt"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(task_state(&o), "reviewing");
    assert!(build.stdout.contains("invalid_json"), "{build:?}");

    let resumed = o.ratchet(&["continue"]);
    assert_eq!(resumed.exit_code, 0, "{resumed:?}");
    assert_eq!(task_state(&o), "approval_required");
    assert!(
        resumed.stdout.contains("resumed from reviewing"),
        "{resumed:?}"
    );
    assert_pinned_digests(&o);
    o.finish();
}

#[test]
fn build_blocked_on_missing_verification_then_continue() {
    let Some(mut o) = Oracle::start(
        "build_blocked_on_missing_verification_then_continue",
        Slice::R3,
    ) else {
        return;
    };
    let script = prepared(
        &mut o,
        vec![
            plan_step(),
            codex_edit("wrote hello.txt", &[("hello.txt", "hello world\n")]),
            review_pass(),
        ],
        &Build {
            verification: None,
            ..Build::default()
        },
    );
    let build = o.ratchet(&["build", "Create hello.txt"]);
    assert_eq!(build.exit_code, 0, "{build:?}");
    assert_eq!(task_state(&o), "verifying");
    assert!(
        build.stdout.contains("tests_passed"),
        "the gap names the missing evidence: {build:?}"
    );

    o.write("ratchet.yaml", &config(&script, &Build::default()));
    let resumed = o.ratchet(&["continue"]);
    assert_eq!(resumed.exit_code, 0, "{resumed:?}");
    assert_eq!(task_state(&o), "approval_required");
    o.finish();
}

#[test]
fn build_refusals() {
    let Some(mut o) = Oracle::start("build_refusals", Slice::R3) else {
        return;
    };
    let script = prepared(
        &mut o,
        vec![],
        &Build {
            grant: "read_only",
            ..Build::default()
        },
    );

    let read_only = o.ratchet(&["build", "Do it"]);
    assert_eq!(read_only.exit_code, 1, "{read_only:?}");
    assert!(
        read_only.stdout.contains("workspace_write"),
        "{read_only:?}"
    );

    o.write("ratchet.yaml", &config(&script, &Build::default()));
    o.git_commit_all("config");
    o.write("README.md", "# changed\n");
    let dirty = o.ratchet(&["build", "Do it"]);
    assert_eq!(dirty.exit_code, 1, "{dirty:?}");
    assert!(dirty.stdout.contains("uncommitted changes"), "{dirty:?}");
    o.git_commit_all("readme");

    let two_agents = config(&script, &Build::default()).replace(
        "verification:",
        "  claude:\n    backend: runner\n    adapter: claude_code\nverification:",
    );
    o.write("ratchet.yaml", &two_agents);
    o.git_commit_all("two agents");
    let ambiguous = o.ratchet(&["build", "Do it"]);
    assert_eq!(ambiguous.exit_code, 1, "{ambiguous:?}");
    assert!(ambiguous.stdout.contains("--agent"), "{ambiguous:?}");

    let unknown = o.ratchet(&["build", "Do it", "--agent", "nobody"]);
    assert_eq!(unknown.exit_code, 1, "{unknown:?}");

    o.write(
        "ratchet.yaml",
        "agents:\n  gpt: {backend: api, adapter: openai}\n",
    );
    o.git_commit_all("api only");
    let no_runner = o.ratchet(&["build", "Do it"]);
    assert_eq!(no_runner.exit_code, 1, "{no_runner:?}");
    assert!(
        no_runner.stdout.contains("no runner-backed agent"),
        "{no_runner:?}"
    );

    assert_eq!(o.ledger().count("runs"), 0, "refusals dispatch nothing");
    let approve_missing = o.ratchet(&[
        "approve",
        "0123456789abcdef0123456789abcdef",
        "--by",
        "utku",
    ]);
    assert_eq!(approve_missing.exit_code, 1, "{approve_missing:?}");
    let continue_nothing = o.ratchet(&["continue"]);
    assert_eq!(continue_nothing.exit_code, 1, "{continue_nothing:?}");
    o.finish();
}
