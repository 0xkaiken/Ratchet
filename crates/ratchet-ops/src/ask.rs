//! `ask`: one configured agent, one prompt, one crash-safe run (reference
//! `ratchet/cli/main.py::ask`).

use std::path::Path;

use ratchet_api::{AskReport, RunSummary};
use ratchet_config::{ConfigError, WorkspaceLayout, load_config};
use ratchet_domain::agent::AgentRequest;
use ratchet_domain::vocab::AgentRole;
use ratchet_store::Store;

use crate::agents::{build_agent, resolve_settings};
use crate::{Env, OpsError};

/// Refusals (unknown agent, uninitialized workspace, unknown adapter,
/// backend mismatch) return `Err` before any run exists; provider failures
/// are durable run history and come back inside the report.
pub async fn ask(
    root: &Path,
    env: &dyn Env,
    provider: &str,
    prompt: &str,
    role: AgentRole,
    model: Option<&str>,
) -> Result<AskReport, OpsError> {
    let config = load_config(root)?;
    let Some(agent_config) = config.agent(provider) else {
        let mut names: Vec<&str> = config.agents.iter().map(|(n, _)| n.as_str()).collect();
        names.sort_unstable();
        let known = if names.is_empty() {
            "(none configured)".to_owned()
        } else {
            names.join(", ")
        };
        return Err(OpsError::Config(ConfigError(format!(
            "unknown agent '{provider}' — configured agents: {known}"
        ))));
    };
    let settings = resolve_settings(model, env, Some(agent_config));

    let layout = WorkspaceLayout::new(root);
    if !layout.db_path.exists() {
        return Err(OpsError::Config(ConfigError(format!(
            "workspace not initialized - run 'ratchet init' in {} first",
            root.display()
        ))));
    }
    let mut store = Store::open(&layout.db_path)?;
    let agent = build_agent(provider, &settings, agent_config, root)?;

    let request = AgentRequest::new(prompt, role);
    let outcome = ratchet_engine::run_ask(
        &mut store,
        agent.as_ref(),
        &request,
        settings.model.clone(),
        None,
        None,
    )
    .await?;
    Ok(AskReport {
        provider: provider.to_owned(),
        model: settings.model,
        run: RunSummary {
            id: outcome.run.id,
            status: outcome.run.status.as_str().to_owned(),
            input_size: outcome.run.input_size,
            output_size: outcome.run.output_size,
        },
        output: outcome.response.map(|r| r.output),
        error: outcome.error,
    })
}
