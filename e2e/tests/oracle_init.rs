//! `ratchet init`: workspace discovery, profile/config files, workspace row.

use ratchet_e2e::{Oracle, Slice};

#[test]
fn init_fresh_folder() {
    let Some(mut o) = Oracle::start("init_fresh_folder", Slice::R1) else {
        return;
    };

    let step = o.ratchet(&["init"]);
    assert_eq!(step.exit_code, 0, "init failed: {step:?}");
    assert!(o.workspace().join("ratchet.yaml").is_file());
    assert!(
        o.workspace()
            .join(".ratchet")
            .join("profile.yaml")
            .is_file()
    );

    let workspaces = o.ledger().rows("workspaces");
    assert_eq!(workspaces.len(), 1);
    assert_eq!(workspaces[0]["kind"], "folder");

    o.capture_files(&["ratchet.yaml", ".ratchet/profile.yaml"]);
    o.finish();
}

#[test]
fn init_discovers_project_facts() {
    let Some(mut o) = Oracle::start("init_discovers_project_facts", Slice::R1) else {
        return;
    };

    // A git repository whose HEAD names a non-default branch.
    o.write(".git/HEAD", "ref: refs/heads/trunk\n");
    o.write(
        "pyproject.toml",
        "[project]\nname = \"demo\"\ndependencies = [\"fastapi\"]\n\n[tool.pytest.ini_options]\n",
    );
    o.write("uv.lock", "");
    o.write("package.json", "{\"name\": \"demo\", \"dependencies\": {\"react\": \"19\"}, \"scripts\": {\"test\": \"vitest\"}}\n");
    o.write("pnpm-lock.yaml", "");
    o.write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\n\n[dependencies]\ntokio = \"1\"\n",
    );
    o.write("vite.config.ts", "export default {}\n");
    o.write("AGENTS.md", "# agents\n");
    o.write("docs/CLAUDE.md", "# claude\n");
    o.write("src/app.py", "print('x')\n");
    o.write("web/main.tsx", "export {}\n");
    o.write("src/lib.rs", "\n");
    o.write("node_modules/ignored/index.go", "package ignored\n");

    let step = o.ratchet(&["init"]);
    assert_eq!(step.exit_code, 0, "init failed: {step:?}");

    let profile = std::fs::read_to_string(o.workspace().join(".ratchet").join("profile.yaml"))
        .expect("read profile");
    assert!(profile.contains("default_branch: trunk"), "{profile}");
    assert!(
        !profile.contains("- go\n"),
        "node_modules must be excluded: {profile}"
    );
    assert_eq!(o.ledger().rows("workspaces")[0]["kind"], "git_repo");

    o.capture_files(&[".ratchet/profile.yaml"]);
    o.finish();
}

#[test]
fn init_is_idempotent_and_keeps_config() {
    let Some(mut o) = Oracle::start("init_is_idempotent_and_keeps_config", Slice::R1) else {
        return;
    };

    let custom = "agents:\n  local:\n    backend: api\n    adapter: openai_compatible\n    model: tiny\n    base_url: http://127.0.0.1:9/v1\n";
    o.write("ratchet.yaml", custom);

    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    let first_id = o.ledger().rows("workspaces")[0]["id"].clone();

    o.write("AGENTS.md", "# added after the first init\n");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);

    let workspaces = o.ledger().rows("workspaces");
    assert_eq!(
        workspaces.len(),
        1,
        "re-init must not duplicate the workspace row"
    );
    assert_eq!(workspaces[0]["id"], first_id);
    let config = std::fs::read_to_string(o.workspace().join("ratchet.yaml")).expect("read config");
    assert_eq!(
        config, custom,
        "init must never overwrite an existing ratchet.yaml"
    );
    let profile = std::fs::read_to_string(o.workspace().join(".ratchet").join("profile.yaml"))
        .expect("read profile");
    assert!(
        profile.contains("AGENTS.md"),
        "re-init must refresh the profile: {profile}"
    );

    o.capture_files(&["ratchet.yaml", ".ratchet/profile.yaml"]);
    o.finish();
}

#[test]
fn init_non_ascii_names() {
    // Workspace name, identity key (Windows lower-cases it, and 'İ' lowers
    // to two code points) and a branch name that PyYAML must escape.
    let Some(mut o) = Oracle::start_in("init_non_ascii_names", Slice::R1, "İş Alanı") else {
        return;
    };
    o.write(".git/HEAD", "ref: refs/heads/özellik/ş-1\n");
    o.write("docs/AGENTS.md", "# agents\n");

    let step = o.ratchet(&["init"]);
    assert_eq!(step.exit_code, 0, "init failed: {step:?}");
    let workspaces = o.ledger().rows("workspaces");
    assert_eq!(workspaces[0]["name"], "İş Alanı");

    o.capture_files(&[".ratchet/profile.yaml"]);
    o.finish();
}

#[test]
fn init_yaml_scalars_that_need_quoting() {
    // Branch names PyYAML would otherwise read back as bool / number / null.
    let Some(mut o) = Oracle::start("init_yaml_scalars_that_need_quoting", Slice::R1) else {
        return;
    };
    o.write(".git/HEAD", "ref: refs/heads/1.0\n");
    assert_eq!(o.ratchet(&["init"]).exit_code, 0);
    o.capture_files(&[".ratchet/profile.yaml"]);

    for branch in ["yes", "null", "0x1F", "#hash", "- dash", "a: b"] {
        o.write(".git/HEAD", &format!("ref: refs/heads/{branch}\n"));
        assert_eq!(o.ratchet(&["init"]).exit_code, 0);
        let profile = std::fs::read_to_string(o.workspace().join(".ratchet").join("profile.yaml"))
            .expect("read profile");
        o.attach(
            &format!("profile for branch {branch:?}"),
            serde_json::Value::String(profile),
        );
    }
    o.finish();
}
