//! Settings resolution and the adapter registry (reference
//! `relay/agents/config.py::resolve_settings` and `registry.py`).

use std::path::Path;

use relay_config::ConfigError;
use relay_config::config::{AgentConfig, DEFAULT_MODEL};
use relay_domain::agent::{Agent, AgentSettings};
use relay_domain::vocab::{BackendType, HarnessCapability};
use relay_harness::adapters::antigravity_cli::AntigravityCli;
use relay_harness::adapters::claude_code::ClaudeCode;
use relay_harness::adapters::codex_cli::CodexCli;
use relay_harness::{HarnessAgent, HarnessProfile};
use relay_providers::OpenAiCompatible;

use crate::{Env, OpsError};

pub const ENV_MODEL: &str = "RELAY_MODEL";
pub const ENV_BASE_URL: &str = "OPENAI_BASE_URL";
pub const ENV_API_KEY: &str = "OPENAI_API_KEY";

/// Fixed precedence: CLI flag > environment > relay.yaml > default.
pub fn resolve_settings(
    cli_model: Option<&str>,
    env: &dyn Env,
    agent: Option<&AgentConfig>,
) -> AgentSettings {
    let model = cli_model
        .map(str::to_owned)
        .or_else(|| env.var(ENV_MODEL))
        .or_else(|| agent.and_then(|a| a.model.clone()))
        .unwrap_or_else(|| DEFAULT_MODEL.to_owned());
    let base_url = env
        .var(ENV_BASE_URL)
        .or_else(|| agent.and_then(|a| a.base_url.clone()));
    AgentSettings {
        adapter: agent.map_or_else(|| "openai".to_owned(), |a| a.adapter.clone()),
        model: Some(model),
        base_url,
        api_key_env: env
            .var("RELAY_API_KEY_ENV")
            .unwrap_or_else(|| ENV_API_KEY.to_owned()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Adapter {
    OpenAi,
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
            Adapter::OpenAi => BackendType::Api,
            Adapter::Codex | Adapter::Claude | Adapter::Antigravity => BackendType::Harness,
        }
    }
}

/// Every registered adapter name, aliases included.
const REGISTRY: &[(&str, Adapter)] = &[
    ("openai", Adapter::OpenAi),
    ("openai_compatible", Adapter::OpenAi),
    ("gpt", Adapter::OpenAi),
    ("codex_cli", Adapter::Codex),
    ("codex", Adapter::Codex),
    ("claude_code", Adapter::Claude),
    ("antigravity_cli", Adapter::Antigravity),
    ("agy", Adapter::Antigravity),
];

/// A registered adapter's execution family and declared harness
/// capabilities (API adapters declare none), or `None` when the name is not
/// registered.
pub fn adapter_profile(name: &str) -> Option<(BackendType, &'static [HarnessCapability])> {
    let (_, adapter) = REGISTRY.iter().find(|(n, _)| *n == name)?;
    let capabilities: &'static [HarnessCapability] = match adapter {
        Adapter::OpenAi => &[],
        Adapter::Codex => CodexCli.capabilities(),
        Adapter::Claude => ClaudeCode.capabilities(),
        Adapter::Antigravity => AntigravityCli.capabilities(),
    };
    Some((adapter.backend(), capabilities))
}

/// Resolve and construct one configured agent. Refusals, all before any
/// process could start: unknown adapter, then a backend mismatch between
/// the config's declaration and the adapter's execution family.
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
    let options = config.harness.clone();
    let settings = settings.clone();
    Ok(match adapter {
        Adapter::OpenAi => Box::new(OpenAiCompatible::new(settings)),
        Adapter::Codex => Box::new(
            HarnessAgent::new(CodexCli, settings, options, root)
                .with_mcp(crate::mcp::selection(*adapter, name)?),
        ),
        Adapter::Claude => Box::new(
            HarnessAgent::new(ClaudeCode, settings, options, root)
                .with_mcp(crate::mcp::selection(*adapter, name)?),
        ),
        Adapter::Antigravity => {
            Box::new(HarnessAgent::new(AntigravityCli, settings, options, root))
        }
    })
}
