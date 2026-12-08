//! Read-only catalogs for the desktop model picker. A catalog request
//! never sends a prompt or returns provider credentials or raw CLI output.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use ratchet_api::ModelOption;
use ratchet_config::load_config;
use ratchet_providers::openai::{DEFAULT_BASE_URL, list_model_ids};
use ratchet_runner::RunnerProfile;
use ratchet_runner::adapters::{
    antigravity_cli::AntigravityCli, claude_code::ClaudeCode, codex_cli::CodexCli,
};
use ratchet_runner::discovery::which_on_absolute_path;
use ratchet_runner::env_policy::{DEFAULT_CONFLICT_VARIABLES, build_child_env, parent_env};
use ratchet_runner::process::{LaunchSpec, execute};
use serde_json::Value;

use crate::agents::{Adapter, ENV_BASE_URL, resolve_settings};
use crate::{Env, OpsError};

fn unavailable(message: impl Into<String>) -> OpsError {
    OpsError::operation("state_refused", message)
}

pub async fn list(
    root: &Path,
    env: &(dyn Env + Sync),
    agent: &str,
) -> Result<Vec<ModelOption>, OpsError> {
    let config = load_config(root)?;
    let agent = config
        .agent(agent)
        .ok_or_else(|| OpsError::operation("not_found", "Agent not found."))?;
    let adapter = Adapter::named(&agent.adapter)
        .filter(|adapter| adapter.backend() == agent.backend)
        .ok_or_else(|| unavailable("This adapter does not provide a model catalog."))?;
    let mut models = if adapter == Adapter::OpenAi {
        let settings = resolve_settings(None, env, Some(agent));
        let trusted_url = env
            .var(ENV_BASE_URL)
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_owned());
        // A workspace YAML file alone must not send a key to a new host
        // when the user merely opens a screen.
        if settings
            .base_url
            .as_deref()
            .is_some_and(|url| url.trim_end_matches('/') != trusted_url.trim_end_matches('/'))
        {
            return Err(unavailable(
                "Set OPENAI_BASE_URL to this provider’s URL to load its catalog.",
            ));
        }
        let key = env
            .var(&settings.api_key_env)
            .filter(|key| !key.is_empty())
            .ok_or_else(|| unavailable(format!("Set {} to load models.", settings.api_key_env)))?;
        list_model_ids(&trusted_url, &key)
            .await
            .map_err(unavailable)?
            .into_iter()
            .map(|id| ModelOption {
                label: id.clone(),
                id,
            })
            .collect()
    } else {
        if agent
            .runner
            .as_ref()
            .is_some_and(|profile| profile.executable_path.is_some())
        {
            return Err(unavailable(
                "This agent uses a custom executable. Its configured model is available.",
            ));
        }
        runner_models(adapter).await?
    };
    let mut seen = HashSet::new();
    models.retain(|model| {
        !model.id.is_empty()
            && model.id.chars().count() <= 200
            && !model.id.starts_with('-')
            && !model.id.chars().any(char::is_control)
            && seen.insert(model.id.clone())
    });
    Ok(models)
}

async fn runner_models(adapter: Adapter) -> Result<Vec<ModelOption>, OpsError> {
    let (profile, args): (&dyn RunnerProfile, &[&str]) = match adapter {
        Adapter::Codex => (&CodexCli, &["debug", "models"]),
        Adapter::Claude => (
            &ClaudeCode,
            &[
                "--print",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--no-session-persistence",
                "--strict-mcp-config",
                "--tools",
                "",
                "--setting-sources",
                "user",
                "--settings",
                r#"{"disableAllHooks":true}"#,
            ],
        ),
        Adapter::Antigravity => (&AntigravityCli, &["models"]),
        Adapter::OpenAi => unreachable!("API catalogs do not launch a runner"),
    };
    let command = profile.command();
    let executable = which_on_absolute_path(command)
        .ok_or_else(|| unavailable(format!("{command} was not found on PATH.")))?;
    let parent = parent_env();
    let conflicts = [
        DEFAULT_CONFLICT_VARIABLES,
        profile.extra_conflict_variables(),
    ]
    .concat();
    let cwd = parent
        .get(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    let input = concat!(
        r#"{"type":"control_request","request_id":"ratchet-models","request":{"subtype":"initialize"}}"#,
        "\n",
    );
    let outcome = execute(&LaunchSpec {
        argv: std::iter::once(executable.to_string_lossy().into_owned())
            .chain(args.iter().map(|arg| (*arg).to_owned()))
            .collect(),
        cwd,
        env: build_child_env(&parent, &conflicts, profile.self_allowed_env()),
        timeout: Duration::from_secs(if adapter == Adapter::Claude { 20 } else { 10 }),
        output_limit: 2 * 1024 * 1024,
        stdin_data: (adapter == Adapter::Claude).then(|| input.as_bytes().to_vec()),
    })
    .await
    .map_err(|_| unavailable(format!("Could not start {command} to load models.")))?;
    if outcome.exit_code != Some(0) || outcome.timed_out || outcome.stdout.truncated {
        if adapter == Adapter::Antigravity
            && [&outcome.stdout.text, &outcome.stderr.text]
                .iter()
                .any(|stream| stream.contains("Please sign in"))
        {
            return Err(unavailable("Sign in to Antigravity CLI to load models."));
        }
        return Err(unavailable(format!(
            "{command} could not list models. Check its version and sign-in."
        )));
    }
    let stdout = &outcome.stdout.text;
    let models = match adapter {
        Adapter::Codex => serde_json::from_str::<Value>(stdout)
            .ok()
            .and_then(|response| json_models(&response["models"], "slug", "display_name")),
        Adapter::Claude => stdout
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|event| event["response"]["request_id"] == "ratchet-models")
            .and_then(|event| {
                json_models(
                    &event["response"]["response"]["models"],
                    "value",
                    "displayName",
                )
            }),
        Adapter::Antigravity => Some(
            stdout
                .lines()
                .filter_map(|line| {
                    let (id, label) = line.trim().split_once(char::is_whitespace)?;
                    (id.contains('-') && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
                        .then(|| ModelOption {
                            id: id.to_owned(),
                            label: label.trim().to_owned(),
                        })
                })
                .collect(),
        ),
        Adapter::OpenAi => unreachable!("API catalogs do not launch a runner"),
    };
    models.ok_or_else(|| unavailable(format!("{command} returned an unreadable model catalog.")))
}

fn json_models(value: &Value, id_key: &str, label_key: &str) -> Option<Vec<ModelOption>> {
    Some(
        value
            .as_array()?
            .iter()
            .filter_map(|item| {
                if item["disabled"] == true
                    || item["visibility"]
                        .as_str()
                        .is_some_and(|value| value != "list")
                {
                    return None;
                }
                let id = item[id_key].as_str()?;
                let label = item[label_key]
                    .as_str()
                    .filter(|label| !label.is_empty())
                    .unwrap_or(id);
                Some(ModelOption {
                    id: id.to_owned(),
                    label: label.to_owned(),
                })
            })
            .collect(),
    )
}
