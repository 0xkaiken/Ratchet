//! Draft tasks, addressed human messages and the run history (SPEC §9, §20,
//! §25; App. D.5–D.8): `task-create`, `message-send`, `history`.

use std::path::PathBuf;

use ratchet_e2e::scripts::codex_step;
use ratchet_e2e::{Oracle, Slice, fake_runner_path, yaml_path};
use serde_json::json;

fn config(script: &std::path::Path) -> String {
    let exe = yaml_path(&fake_runner_path());
    let agent = |name: &str| {
        format!(
            "  {name}:\n    backend: runner\n    adapter: codex_cli\n    runner:\n      executable_path: {exe}\n      extra_args: ['--fake-script', {script}]\n      timeout_seconds: 30\n",
            script = yaml_path(script),
        )
    };
    format!(
        "agents:\n{}{}roles:\n  planner: pl\n",
        agent("codex"),
        agent("pl")
    )
}

fn prepared(o: &mut Oracle) -> PathBuf {
    let script = o.scratch("script.json");
    let steps = json!({"steps": [codex_step("Hello there."), codex_step("Second answer.")]});
    std::fs::write(&script, steps.to_string()).expect("write script");
    o.write("ratchet.yaml", &config(&script));
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    script
}

#[test]
fn task_create_and_refusals() {
    let Some(mut o) = Oracle::start("task_create_and_refusals", Slice::R4) else {
        return;
    };
    let early = o.ratchet(&["task-create", "Too early"]);
    assert_eq!(early.exit_code, 1, "{early:?}");
    assert!(early.stdout.contains("not initialized"), "{early:?}");

    prepared(&mut o);
    let created = o.ratchet_exact(&["task-create", "  Draft the greeting  "]);
    assert_eq!(created.exit_code, 0, "{created:?}");
    let task: serde_json::Value = serde_json::from_str(created.stdout.trim()).expect("task json");
    assert_eq!(task["title"], "Draft the greeting");
    assert_eq!(task["state"], "created");
    assert!(task["workspace_id"].is_string());

    let blank = o.ratchet(&["task-create", "   "]);
    assert_eq!(blank.exit_code, 1, "{blank:?}");
    let long = o.ratchet(&["task-create", &"x".repeat(201)]);
    assert_eq!(long.exit_code, 1, "{long:?}");

    let id = task["id"].as_str().expect("id").to_owned();
    assert_eq!(o.ratchet(&["status"]).exit_code, 0);
    assert_eq!(o.ratchet(&["inspect", &id[..8]]).exit_code, 0);
    assert_eq!(o.ratchet_exact(&["inspect", &id, "--json"]).exit_code, 0);
    let missing = o.ratchet(&["inspect", "ffffffff"]);
    assert_eq!(missing.exit_code, 1, "{missing:?}");
    o.finish();
}

#[test]
fn message_send_matrix() {
    let Some(mut o) = Oracle::start("message_send_matrix", Slice::R4) else {
        return;
    };
    prepared(&mut o);
    let created = o.ratchet_exact(&["task-create", "Coordinate"]);
    let task: serde_json::Value = serde_json::from_str(created.stdout.trim()).expect("task json");
    let id = task["id"].as_str().expect("id").to_owned();
    let prefix = &id[..8];

    let to_role = o.ratchet_exact(&[
        "message-send",
        "@planner",
        "Please plan the greeting.",
        "--by",
        "utku",
        "--task",
        prefix,
    ]);
    assert_eq!(to_role.exit_code, 0, "{to_role:?}");
    assert!(
        to_role.stdout.contains("\"recipient\": \"pl\""),
        "{to_role:?}"
    );
    let direct = o.ratchet_exact(&[
        "message-send",
        "codex",
        "Is hello enough?",
        "--by",
        "utku",
        "--task",
        &id,
        "--type",
        "clarification_request",
    ]);
    assert_eq!(direct.exit_code, 0, "{direct:?}");
    let human = o.ratchet_exact(&[
        "message-send",
        "human:bob",
        "FYI",
        "--by",
        "utku",
        "--task",
        &id,
    ]);
    assert_eq!(human.exit_code, 0, "{human:?}");

    let refusals: &[&[&str]] = &[
        &[
            "message-send",
            "codex",
            "x",
            "--by",
            "utku",
            "--task",
            &id,
            "--type",
            "system",
        ],
        &[
            "message-send",
            "codex",
            "x",
            "--by",
            "utku",
            "--task",
            &id,
            "--type",
            "bogus",
        ],
        &[
            "message-send",
            "codex",
            "x",
            "--by",
            "human:utku",
            "--task",
            &id,
        ],
        &["message-send", "codex", "x", "--by", "ut ku", "--task", &id],
        &[
            "message-send",
            "codex",
            "   ",
            "--by",
            "utku",
            "--task",
            &id,
        ],
        &["message-send", "codex", "x", "--by", "utku"],
        &[
            "message-send",
            "codex",
            "x",
            "--by",
            "utku",
            "--task",
            "zzzzzzzz",
        ],
        &[
            "message-send",
            "@nobody",
            "x",
            "--by",
            "utku",
            "--task",
            &id,
        ],
        &["message-send", "@", "x", "--by", "utku", "--task", &id],
        &[
            "message-send",
            "foo:bar",
            "x",
            "--by",
            "utku",
            "--task",
            &id,
        ],
        &["message-send", "co dex", "x", "--by", "utku", "--task", &id],
    ];
    for args in refusals {
        let step = o.ratchet(args);
        assert_eq!(step.exit_code, 1, "{args:?}: {step:?}");
        assert!(step.stdout.starts_with("ERROR"), "{args:?}: {step:?}");
    }
    assert_eq!(o.ledger().count("messages"), 3, "refusals persist nothing");
    assert_eq!(o.ledger().count("runs"), 0, "no agent is invoked");
    o.finish();
}

#[test]
fn history_lists_and_details_runs() {
    let Some(mut o) = Oracle::start("history_lists_and_details_runs", Slice::R4) else {
        return;
    };
    let early = o.ratchet(&["history"]);
    assert_eq!(early.exit_code, 1, "{early:?}");

    prepared(&mut o);
    let empty = o.ratchet_exact(&["history", "--json"]);
    assert_eq!(empty.exit_code, 0, "{empty:?}");
    assert_eq!(o.ratchet(&["ask", "codex", "Say hello"]).exit_code, 0);
    assert_eq!(o.ratchet(&["ask", "codex", "Say it again"]).exit_code, 0);

    assert_eq!(o.ratchet(&["history"]).exit_code, 0);
    assert_eq!(o.ratchet(&["history", "--limit", "1"]).exit_code, 0);
    let listed = o.ratchet_exact(&["history", "--json"]);
    assert_eq!(listed.exit_code, 0, "{listed:?}");
    let runs: serde_json::Value = serde_json::from_str(&listed.stdout).expect("runs json");
    assert_eq!(runs.as_array().map(Vec::len), Some(2));

    let run_id = runs[1]["id"].as_str().expect("id").to_owned();
    let detail = o.ratchet(&["history", "--full", &run_id]);
    assert_eq!(detail.exit_code, 0, "{detail:?}");
    assert!(detail.stdout.contains("Hello there."), "{detail:?}");
    let missing = o.ratchet(&["history", "--full", "nope"]);
    assert_eq!(missing.exit_code, 1, "{missing:?}");
    o.finish();
}

/// `message-send --room` persists a human message into a Room: role
/// addresses resolve through the Room's seats, the Room's OPEN fence
/// applies, and a task named alongside must belong to that Room.
#[test]
fn message_send_to_rooms() {
    let Some(mut o) = Oracle::start("message_send_to_rooms", Slice::R6(6)) else {
        return;
    };
    prepared(&mut o);
    assert_eq!(o.ratchet(&["room", "create", "Design"]).exit_code, 0);
    // A rebound seat routes the role, not the config binding.
    assert_eq!(
        o.ratchet(&["room", "bind", "Design", "planner", "codex"])
            .exit_code,
        0
    );
    let to_seat = o.ratchet_exact(&[
        "message-send",
        "@planner",
        "Please plan in the Room.",
        "--by",
        "utku",
        "--room",
        "design",
    ]);
    assert_eq!(to_seat.exit_code, 0, "{to_seat:?}");
    assert!(
        to_seat.stdout.contains("\"recipient\": \"codex\""),
        "{to_seat:?}"
    );
    let direct = o.ratchet_exact(&[
        "message-send",
        "pl",
        "FYI",
        "--by",
        "utku",
        "--room",
        "Design",
        "--type",
        "note",
    ]);
    assert_eq!(direct.exit_code, 0, "{direct:?}");

    let created = o.ratchet_exact(&["task-create", "Standalone"]);
    let task: serde_json::Value = serde_json::from_str(created.stdout.trim()).expect("task json");
    let id = task["id"].as_str().expect("id").to_owned();
    for (args, expected) in [
        (
            vec![
                "message-send",
                "pl",
                "x",
                "--by",
                "utku",
                "--room",
                "Design",
                "--task",
                &id,
            ],
            "task does not belong to the selected Room",
        ),
        (
            vec![
                "message-send",
                "pl",
                "x",
                "--by",
                "utku",
                "--room",
                "Nowhere",
            ],
            "does not exist in this workspace",
        ),
        (
            vec![
                "message-send",
                "@reviewer",
                "x",
                "--by",
                "utku",
                "--room",
                "Design",
            ],
            "",
        ),
    ] {
        let refused = o.ratchet(&args);
        assert_eq!(refused.exit_code, 1, "{refused:?}");
        assert!(refused.stdout.contains(expected), "{expected}: {refused:?}");
    }

    assert_eq!(o.ratchet(&["room", "close", "Design"]).exit_code, 0);
    let closed = o.ratchet(&[
        "message-send",
        "pl",
        "Anyone?",
        "--by",
        "utku",
        "--room",
        "Design",
    ]);
    assert_eq!(closed.exit_code, 1, "{closed:?}");
    assert!(closed.stdout.contains("is closed"), "{closed:?}");
    assert_eq!(o.ratchet(&["room", "resume", "Design"]).exit_code, 0);
    o.finish();
}
