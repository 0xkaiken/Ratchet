//! `ratchet status`: not-initialized hint, agent table, key presence.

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
fn status_reports_agents_and_key_presence() {
    let Some(mut o) = Oracle::start("status_reports_agents_and_key_presence", Slice::R1) else {
        return;
    };

    o.write(
        "ratchet.yaml",
        &format!(
            "agents:\n\
             \x20 gpt:\n\
             \x20   backend: api\n\
             \x20   adapter: openai\n\
             \x20   model: gpt-4o-mini\n\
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

    o.remove_env("OPENAI_API_KEY");
    let without_key = o.ratchet(&["status"]);
    assert_eq!(without_key.exit_code, 0, "{without_key:?}");
    assert!(
        without_key.stdout.contains("not configured"),
        "{without_key:?}"
    );

    o.set_env("OPENAI_API_KEY", "sk-oracle-test-key");
    let with_key = o.ratchet(&["status"]);
    assert_eq!(with_key.exit_code, 0, "{with_key:?}");
    assert!(
        !with_key.stdout.contains("sk-oracle-test-key"),
        "status must never print keys"
    );
    assert!(
        with_key.stdout.contains("runner-owned auth"),
        "{with_key:?}"
    );

    o.finish();
}
