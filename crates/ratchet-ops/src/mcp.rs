//! Reads desktop-owned selections and exposes registration names to the UI.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ratchet_api::McpServerOption;
use ratchet_config::load_config;
use ratchet_domain::vocab::BackendType;
use ratchet_runner::mcp::{McpSelection, claude_servers, codex_servers};
use serde::Deserialize;

use crate::OpsError;
use crate::agents::Adapter;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DesktopSettings {
    #[serde(default)]
    mcp_servers: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

pub(crate) fn selection(adapter: Adapter, agent: &str) -> Result<Option<McpSelection>, OpsError> {
    let wrap = match adapter {
        Adapter::Codex => McpSelection::Codex,
        Adapter::Claude => McpSelection::Claude,
        _ => return Ok(None),
    };
    let (Some(file), Ok(workspace)) = (
        std::env::var_os("RATCHET_DESKTOP_MCP_SETTINGS"),
        std::env::var("RATCHET_DESKTOP_MCP_WORKSPACE"),
    ) else {
        return Ok(None);
    };
    let settings: DesktopSettings = match std::fs::read(PathBuf::from(file)) {
        Ok(body) => serde_json::from_slice(&body).map_err(|_| {
            OpsError::Refused("Could not read the desktop MCP settings.".to_owned())
        })?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => DesktopSettings::default(),
        Err(_) => {
            return Err(OpsError::Refused(
                "Could not read the desktop MCP settings.".to_owned(),
            ));
        }
    };
    Ok(settings
        .mcp_servers
        .get(&workspace)
        .and_then(|agents| agents.get(agent))
        .cloned()
        .map(wrap))
}

pub async fn registered(root: &Path, name: &str) -> Result<Vec<McpServerOption>, OpsError> {
    let config = load_config(root)?;
    let agent = config
        .agent(name)
        .ok_or_else(|| OpsError::operation("not_found", "Agent not found."))?;
    if agent.backend != BackendType::Runner {
        return Ok(Vec::new());
    }
    let servers = match Adapter::named(&agent.adapter) {
        Some(Adapter::Codex) => codex_servers(root).await,
        Some(Adapter::Claude) => claude_servers(root),
        _ => return Ok(Vec::new()),
    }
    .map_err(|err| OpsError::operation("state_refused", err.message))?;
    Ok(servers
        .into_iter()
        .map(|server| McpServerOption {
            name: server.name,
            enabled: server.enabled,
        })
        .collect())
}
