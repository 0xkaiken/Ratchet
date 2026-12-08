//! Settings resolution and the runner adapter registry.

use std::path::Path;

use ratchet_config::ConfigError;
use ratchet_config::config::AgentConfig;
use ratchet_domain::agent::{Agent, AgentSettings};
use ratchet_domain::vocab::{BackendType, RunnerCapability};
use ratchet_runner::adapters::antigravity_cli::AntigravityCli;
use ratchet_runner::adapters::claude_code::ClaudeCode;
use ratchet_runner::adapters::codex_cli::CodexCli;
use ratchet_runner::discovery::which_on_absolute_path;
use ratchet_runner::{RunnerAgent, RunnerProfile};

/// One coding-agent runner checked on `PATH` for interactive setup screens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedRunner {
    pub adapter: &'static str,
    pub label: &'static str,
    pub command: &'static str,
    pub can_edit: bool,
    pub installed: bool,
}

/// Probe which built-in coding-agent CLIs exist on `PATH` (read-only).
pub fn detect_installed_runners() -> Vec<DetectedRunner> {
    let entries: &[(&'static str, &'static str, &'static str, bool)] = &[
        ("claude_code", "Claude Code", "claude", true),
        ("codex_cli", "Codex", "codex", true),
        ("antigravity_cli", "Antigravity", "agy", false),
    ];
    entries
        .iter()
        .map(|&(adapter, label, command, can_edit)| DetectedRunner {
            adapter,
            label,
            command,
            can_edit,
            installed: which_on_absolute_path(command).is_some(),
        })
        .collect()
}

use crate::{Env, OpsError};

pub const ENV_MODEL: &str = "RATCHET_MODEL";

/// Fixed precedence: CLI flag > environment > ratchet.yaml > runner's own default.
pub fn resolve_settings(
    cli_model: Option<&str>,
    env: &dyn Env,
    agent: Option<&AgentConfig>,
) -> AgentSettings {
    let model = cli_model
        .map(str::to_owned)
        .or_else(|| env.var(ENV_MODEL))
        .or_else(|| agent.and_then(|a| a.model.clone()));
    AgentSettings {
        adapter: agent.map_or_else(String::new, |a| a.adapter.clone()),
        model,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Adapter {
    Codex,
    Claude,
    Antigravity,
}

impl Adapter {
    pub(crate) fn named(name: &str) -> Option<Self> {
        REGISTRY
            .iter()
            .find(|(registered, _)| *registered == name)
            .map(|(_, adapter)| *adapter)
    }

    pub(crate) fn backend(self) -> BackendType {
        match self {
            Adapter::Codex | Adapter::Claude | Adapter::Antigravity => BackendType::Runner,
        }
    }
}

/// Every registered runner adapter name, aliases included.
const REGISTRY: &[(&str, Adapter)] = &[
    ("codex_cli", Adapter::Codex),
    ("codex", Adapter::Codex),
    ("claude_code", Adapter::Claude),
    ("antigravity_cli", Adapter::Antigravity),
    ("agy", Adapter::Antigravity),
];

/// A registered adapter's execution family and declared runner capabilities,
/// or `None` when the name is not registered.
pub fn adapter_profile(name: &str) -> Option<(BackendType, &'static [RunnerCapability])> {
    let (_, adapter) = REGISTRY.iter().find(|(n, _)| *n == name)?;
    let capabilities: &'static [RunnerCapability] = match adapter {
        Adapter::Codex => CodexCli.capabilities(),
        Adapter::Claude => ClaudeCode.capabilities(),
        Adapter::Antigravity => AntigravityCli.capabilities(),
    };
    Some((adapter.backend(), capabilities))
}

/// Resolve and construct one configured coding-agent runner. Refusals happen
/// before any child process could start.
pub fn build_agent(
    name: &str,
    settings: &AgentSettings,
    config: &AgentConfig,
    workspace_root: &Path,
) -> Result<Box<dyn Agent>, OpsError> {
    let Some((_, adapter)) = REGISTRY.iter().find(|(n, _)| *n == settings.adapter) else {
        let mut known: Vec<&str> = REGISTRY.iter().map(|(n, _)| *n).collect();
        known.sort_unstable();
        return Err(OpsError::UnknownAdapter(format!(
            "unknown agent adapter '{}' — known adapters: {}",
            settings.adapter,
            known.join(", ")
        )));
    };
    if adapter.backend() != config.backend {
        return Err(OpsError::Config(ConfigError(format!(
            "agent '{name}' declares backend '{}' but adapter '{}' executes as '{}' — fix 'backend:' or pick the matching adapter",
            config.backend.as_str(),
            settings.adapter,
            adapter.backend().as_str()
        ))));
    }
    let root = workspace_root.to_path_buf();
    let options = config.runner.clone();
    let settings = settings.clone();
    Ok(match adapter {
        Adapter::Codex => Box::new(
            RunnerAgent::new(CodexCli, settings, options, root)
                .with_mcp(crate::mcp::selection(*adapter, name)?),
        ),
        Adapter::Claude => Box::new(
            RunnerAgent::new(ClaudeCode, settings, options, root)
                .with_mcp(crate::mcp::selection(*adapter, name)?),
        ),
        Adapter::Antigravity => Box::new(RunnerAgent::new(AntigravityCli, settings, options, root)),
    })
}
