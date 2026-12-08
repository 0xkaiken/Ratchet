//! `init` and `status` (reference `ratchet/cli/main.py::init/status` and
//! `ratchet.context.workspace.initialize_workspace`).

use std::path::Path;

use ratchet_api::{AgentRow, InitReport, RoomSummary, StatusReport, WorkspaceSummary};
use ratchet_config::config::DEFAULT_RATCHET_YAML;
use ratchet_config::{RatchetConfig, WorkspaceLayout, discover_profile, identity_key, load_config};
use ratchet_domain::vocab::BackendType;
use ratchet_domain::{Timestamp, Workspace, WorkspaceKind, new_id};
use ratchet_engine::discussion::DiscussionView;
use ratchet_store::Store;

use crate::{Env, OpsError};

fn io(context: &str, err: std::io::Error) -> OpsError {
    OpsError::Io(format!("{context}: {err}"))
}

/// Idempotent workspace initialization: one workspace row per canonical
/// path, a refreshed `.ratchet/profile.yaml`, and a default `ratchet.yaml` only
/// when none exists.
pub fn init(root: &Path, env: &dyn Env) -> Result<InitReport, OpsError> {
    let layout = WorkspaceLayout::new(root);
    std::fs::create_dir_all(layout.data_dir()).map_err(|e| io("cannot create .ratchet", e))?;
    let store = Store::open(&layout.db_path)?;

    let key = identity_key(root).map_err(|e| io("cannot resolve workspace path", e))?;
    let profile = discover_profile(root);
    ratchet_config::write_text(&layout.profile_path, &profile.to_yaml())
        .map_err(|e| io("cannot write .ratchet/profile.yaml", e))?;

    let workspace = match store.workspace_for_identity(&key)? {
        Some(existing) => existing,
        None => {
            let real = ratchet_config::identity::realpath(root)
                .map_err(|e| io("cannot resolve workspace path", e))?;
            let workspace = Workspace {
                id: new_id(),
                name: root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "ratchet-workspace".to_owned()),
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
        ratchet_config::write_text(&layout.config_path, DEFAULT_RATCHET_YAML)
            .map_err(|e| io("cannot write ratchet.yaml", e))?;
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

/// Workspace summary: the current Room, agents, recent tasks and the
/// active task panel.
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
    let current_room = match workspace.active_room_id.as_deref() {
        Some(id) => ratchet_store::rooms::load_room(store.conn(), id)?.map(|room| RoomSummary {
            id: room.id,
            name: room.name,
            status: room.status.as_str().to_owned(),
        }),
        None => None,
    };
    let (tasks, active) = crate::tasks::status_tasks(store.conn())?;
    Ok(StatusReport::Ready {
        workspace: WorkspaceSummary {
            id: workspace.id,
            name: workspace.name,
        },
        agents: agent_rows(&config, env),
        current_room,
        tasks,
        active: active.map(Box::new),
    })
}

/// The five most recent discussions `status` lists after its panels;
/// none for a workspace that is not initialized.
pub fn status_discussions(root: &Path) -> Result<Vec<DiscussionView>, OpsError> {
    let layout = WorkspaceLayout::new(root);
    if !layout.db_path.exists() {
        return Ok(Vec::new());
    }
    let store = Store::open(&layout.db_path)?;
    Ok(crate::discuss::recent_discussions(&store)?)
}

/// The agent table, sorted by name (reference `render._agent_table`).
fn agent_rows(config: &RatchetConfig, env: &dyn Env) -> Vec<AgentRow> {
    let key_env = env
        .var("RATCHET_API_KEY_ENV")
        .unwrap_or_else(|| "OPENAI_API_KEY".to_owned());
    let key_present = env.var(&key_env).is_some_and(|v| !v.is_empty());
    let mut agents: Vec<_> = config.agents.iter().collect();
    agents.sort_by(|a, b| a.0.cmp(&b.0));
    agents
        .into_iter()
        .map(|(name, agent)| {
            let mut model_display = agent.model.clone().unwrap_or_else(|| "-".to_owned());
            if agent.backend == BackendType::Runner
                && let Some(runner) = &agent.runner
            {
                let grant = runner.grant.map_or("default", |g| g.as_str());
                model_display = format!("{model_display} · grant:{grant}");
            }
            let auth = match (agent.backend, key_present) {
                (BackendType::Runner, _) => "runner-owned auth",
                (BackendType::Api, true) => "configured",
                (BackendType::Api, false) => "not configured",
            };
            AgentRow {
                name: name.clone(),
                backend: agent.backend.as_str().to_owned(),
                adapter: agent.adapter.clone(),
                configured_model: agent.model.clone(),
                model_display,
                auth: auth.to_owned(),
            }
        })
        .collect()
}
