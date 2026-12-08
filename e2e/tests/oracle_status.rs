//! `ratchet status`: not-initialized hint and runner agent table.

use ratchet_e2e::{Oracle, Slice, fake_runner_path, yaml_path};

#[test]
fn status_uninitialized() {
    let Some(mut o) = Oracle::start("status_uninitialized", Slice::R1) else {
        return;
    };

    let step = o.ratchet(&["status"]);
    assert!(step.stdout.contains("not initialized"), "{step:?}");
    assert!(
        !o.workspace().join(".ratchet").exists(),
        "status must not initialize"
    );

    o.finish();
}

#[test]
fn status_reports_runner_agents() {
    let Some(mut o) = Oracle::start("status_reports_runner_agents", Slice::R1) else {
        return;
    };

    o.write(
        "ratchet.yaml",
        &format!(
            "agents:\n\
             \x20 codex:\n\
             \x20   backend: runner\n\
             \x20   adapter: codex_cli\n\
             \x20   runner:\n\
             \x20     executable_path: {}\n\
             \x20     grant: workspace_write\n\
             \x20 claude:\n\
             \x20   backend: runner\n\
             \x20   adapter: claude_code\n",
            yaml_path(&fake_runner_path())
        ),
    );
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    o.set_env("OPENAI_API_KEY", "sk-oracle-test-key");
    let status = o.ratchet(&["status"]);
    assert_eq!(status.exit_code, 0, "{status:?}");
    assert!(
        !status.stdout.contains("sk-oracle-test-key"),
        "status must never print host env vars"
    );
    assert!(
        status.stdout.contains("runner-owned auth"),
        "{status:?}"
    );
    assert!(status.stdout.contains("codex_cli"), "{status:?}");
    assert!(status.stdout.contains("claude_code"), "{status:?}");

    o.finish();
}
