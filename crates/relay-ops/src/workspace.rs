//! `init` and `status` (reference `relay/cli/main.py::init/status` and
//! `relay.context.workspace.initialize_workspace`).

use std::path::Path;

use relay_api::{AgentRow, InitReport, StatusReport, WorkspaceSummary};
use relay_config::config::DEFAULT_RELAY_YAML;
use relay_config::{RelayConfig, WorkspaceLayout, discover_profile, identity_key, load_config};
use relay_domain::vocab::BackendType;
use relay_domain::{Timestamp, Workspace, WorkspaceKind, new_id};
use relay_store::{Store, Table};

use crate::{Env, OpsError};

fn io(context: &str, err: std::io::Error) -> OpsError {
    OpsError::Io(format!("{context}: {err}"))
}

/// Idempotent workspace initialization: one workspace row per canonical
/// path, a refreshed `.relay/profile.yaml`, and a default `relay.yaml` only
/// when none exists.
pub fn init(root: &Path, env: &dyn Env) -> Result<InitReport, OpsError> {
    let layout = WorkspaceLayout::new(root);
    std::fs::create_dir_all(layout.data_dir()).map_err(|e| io("cannot create .relay", e))?;
    let store = Store::open(&layout.db_path)?;

    let key = identity_key(root).map_err(|e| io("cannot resolve workspace path", e))?;
    let profile = discover_profile(root);
    relay_config::write_text(&layout.profile_path, &profile.to_yaml())
        .map_err(|e| io("cannot write .relay/profile.yaml", e))?;

    let workspace = match store.workspace_for_identity(&key)? {
        Some(existing) => existing,
        None => {
            let real = relay_config::identity::realpath(root)
                .map_err(|e| io("cannot resolve workspace path", e))?;
            let workspace = Workspace {
                id: new_id(),
                name: root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "relay-workspace".to_owned()),
                path: Some(real.to_string_lossy().into_owned()),
                kind: if root.join(".git").exists() {
                    WorkspaceKind::GitRepo
                } else {
                    WorkspaceKind::Folder
                },
                active_room_id: None,
                created_at: Timestamp::now().to_string(),
            };
            store.insert_workspace(&workspace)?;
            store.register_identity(&workspace.id, &key)?;
            workspace
        }
    };

    if !layout.config_path.exists() {
        relay_config::write_text(&layout.config_path, DEFAULT_RELAY_YAML)
            .map_err(|e| io("cannot write relay.yaml", e))?;
    }
    drop(store);

    let config = load_config(root)?;
    Ok(InitReport {
        root: root.to_string_lossy().into_owned(),
        workspace: WorkspaceSummary {
            id: workspace.id,
            name: workspace.name,
        },
        agents: agent_rows(&config, env),
    })
}

/// Workspace summary. Task, discussion and Room panels are ported with their
/// slices; until then a workspace that has any of them is refused rather
/// than summarized incompletely.
pub fn status(root: &Path, env: &dyn Env) -> Result<StatusReport, OpsError> {
    let config = load_config(root)?;
    let layout = WorkspaceLayout::new(root);
    if !layout.db_path.exists() {
        return Ok(StatusReport::NotInitialized);
    }
    let store = Store::open(&layout.db_path)?;
    let key = identity_key(root).map_err(|e| io("cannot resolve workspace path", e))?;
    let Some(workspace) = store.workspace_for_identity(&key)? else {
        return Ok(StatusReport::NotInitialized);
    };
    if workspace.active_room_id.is_some() {
        return Err(OpsError::Unported {
            what: "status of a workspace with a current Room",
            slice: "R6",
        });
    }
    if store.count(Table::ProtocolExecutions)? > 0 {
        return Err(OpsError::Unported {
            what: "status of a workspace with discussions",
            slice: "R5",
        });
    }
    if store.count(Table::Tasks)? > 0 {
        return Err(OpsError::Unported {
            what: "status of a workspace with tasks",
            slice: "R3",
        });
    }
    Ok(StatusReport::Ready {
        workspace: WorkspaceSummary {
            id: workspace.id,
            name: workspace.name,
        },
        agents: agent_rows(&config, env),
    })
}

/// The agent table, sorted by name (reference `render._agent_table`).
fn agent_rows(config: &RelayConfig, env: &dyn Env) -> Vec<AgentRow> {
    let key_env = env
        .var("RELAY_API_KEY_ENV")
        .unwrap_or_else(|| "OPENAI_API_KEY".to_owned());
    let key_present = env.var(&key_env).is_some_and(|v| !v.is_empty());
    let mut agents: Vec<_> = config.agents.iter().collect();
    agents.sort_by(|a, b| a.0.cmp(&b.0));
    agents
        .into_iter()
        .map(|(name, agent)| {
            let mut model_display = agent.model.clone().unwrap_or_else(|| "-".to_owned());
            if agent.backend == BackendType::Harness
                && let Some(harness) = &agent.harness
            {
                let grant = harness.grant.map_or("default", |g| g.as_str());
                model_display = format!("{model_display} · grant:{grant}");
            }
            let auth = match (agent.backend, key_present) {
                (BackendType::Harness, _) => "harness-owned auth",
                (BackendType::Api, true) => "configured",
                (BackendType::Api, false) => "not configured",
            };
            AgentRow {
                name: name.clone(),
                backend: agent.backend.as_str().to_owned(),
                adapter: agent.adapter.clone(),
                model_display,
                auth: auth.to_owned(),
            }
        })
        .collect()
}
