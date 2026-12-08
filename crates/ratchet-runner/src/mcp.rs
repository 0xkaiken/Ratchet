//! Registered MCP servers and per-run CLI configuration.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ratchet_domain::agent::{AgentError, AgentErrorKind};
use serde_json::{Map, Value, json};
use tempfile::NamedTempFile;

use crate::adapters::codex_cli::CodexCli;
use crate::discovery::which_on_absolute_path;
use crate::env_policy::{DEFAULT_CONFLICT_VARIABLES, build_child_env, parent_env};
use crate::process::{DEFAULT_STREAM_LIMIT, LaunchSpec, execute};
use crate::runtime::RunnerProfile;
use crate::sanitization::redact;

const CODEX_MCP_FLAGS: &[&str] = &["--disable", "plugins", "--disable", "apps"];

#[derive(Debug)]
pub struct RegisteredServer {
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug)]
pub enum McpSelection {
    Codex(Vec<String>),
    Claude(Vec<String>),
}

#[derive(Default)]
pub(crate) struct McpInvocation {
    pub args: Vec<String>,
    pub claude_config: Option<NamedTempFile>,
}

fn refused(message: impl Into<String>) -> AgentError {
    AgentError::new(AgentErrorKind::UnsupportedCapability, message)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

async fn read_codex(
    executable: &str,
    root: &Path,
    env: &BTreeMap<String, String>,
) -> Result<Vec<RegisteredServer>, AgentError> {
    let failed = || refused("Codex could not list its registered MCP servers.");
    let outcome = execute(&LaunchSpec {
        argv: std::iter::once(executable)
            .chain(CODEX_MCP_FLAGS.iter().copied())
            .chain(["mcp", "list", "--json"])
            .map(str::to_owned)
            .collect(),
        cwd: root.to_path_buf(),
        env: env.clone(),
        timeout: Duration::from_secs(15),
        output_limit: DEFAULT_STREAM_LIMIT,
        stdin_data: None,
    })
    .await
    .map_err(|_| failed())?;
    if outcome.exit_code != Some(0) || outcome.timed_out || outcome.stdout.truncated {
        return Err(failed());
    }
    let entries: Vec<Value> = serde_json::from_str(&outcome.stdout.text).map_err(|_| failed())?;
    entries
        .iter()
        .map(|entry| {
            let name = entry["name"]
                .as_str()
                .filter(|name| valid_name(name))
                .ok_or_else(failed)?;
            let enabled = entry["enabled"].as_bool().ok_or_else(failed)? && name != "codex_app";
            Ok(RegisteredServer {
                name: name.to_owned(),
                enabled,
            })
        })
        .collect()
}

pub async fn codex_servers(root: &Path) -> Result<Vec<RegisteredServer>, AgentError> {
    let executable = which_on_absolute_path("codex")
        .ok_or_else(|| refused("Codex CLI was not found on PATH."))?;
    let conflicts = [
        DEFAULT_CONFLICT_VARIABLES,
        CodexCli.extra_conflict_variables(),
    ]
    .concat();
    let env = build_child_env(&parent_env(), &conflicts, CodexCli.self_allowed_env());
    read_codex(&executable.to_string_lossy(), root, &env).await
}

fn read_json(path: &Path) -> Result<Value, AgentError> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|_| refused("Claude Code MCP configuration could not be read.")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(_) => Err(refused("Claude Code MCP configuration could not be read.")),
    }
}

fn claude_config(root: &Path) -> Result<BTreeMap<String, Value>, AgentError> {
    let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }))
        .map(PathBuf::from);
    let personal = match config_dir {
        Some(dir) if dir.is_absolute() => read_json(&dir.join(".claude.json"))?,
        _ => Value::Null,
    };
    let project = read_json(&root.join(".mcp.json"))?;
    let canonical = std::fs::canonicalize(root).ok();
    let local = personal["projects"].as_object().and_then(|projects| {
        projects.iter().find_map(|(path, entry)| {
            let path = Path::new(path);
            (path == root
                || canonical.as_ref().is_some_and(|root| {
                    std::fs::canonicalize(path).is_ok_and(|path| &path == root)
                }))
            .then_some(entry)
        })
    });
    let mut servers = BTreeMap::new();
    for (source, project_scoped) in [
        (Some(&personal), false),
        (Some(&project), true),
        (local, false),
    ]
    .into_iter()
    .filter_map(|(source, project_scoped)| source.map(|source| (source, project_scoped)))
    {
        if let Some(entries) = source["mcpServers"].as_object() {
            servers.extend(
                entries
                    .iter()
                    .filter(|(name, value)| valid_name(name) && value.is_object())
                    .map(|(name, value)| {
                        let mut value = value.clone();
                        if project_scoped
                            && !local.is_some_and(|settings| {
                                settings["enabledMcpjsonServers"]
                                    .as_array()
                                    .is_some_and(|names| names.iter().any(|entry| entry == name))
                            })
                        {
                            value["disabled"] = Value::Bool(true);
                        }
                        (name.clone(), value)
                    }),
            );
        }
    }
    if let Some(disabled) = local.and_then(|entry| entry["disabledMcpServers"].as_array()) {
        for name in disabled.iter().filter_map(Value::as_str) {
            if let Some(server) = servers.get_mut(name) {
                server["disabled"] = Value::Bool(true);
            }
        }
    }
    Ok(servers)
}

pub fn claude_servers(root: &Path) -> Result<Vec<RegisteredServer>, AgentError> {
    Ok(claude_config(root)?
        .into_iter()
        .map(|(name, value)| RegisteredServer {
            name,
            enabled: value["disabled"] != true,
        })
        .collect())
}

fn claude_invocation(root: &Path, selected: &[String]) -> Result<McpInvocation, AgentError> {
    if selected.is_empty() {
        return Ok(McpInvocation::default());
    }
    let mut registry = claude_config(root)?;
    let mut servers = Map::new();
    for name in selected {
        let mut value = registry
            .remove(name)
            .filter(|value| value["disabled"] != true)
            .ok_or_else(|| {
                refused(format!(
                    "Claude Code MCP server '{name}' is missing or disabled."
                ))
            })?;
        // The per-run file must not duplicate static credentials.
        let text = value.to_string();
        let has_headers = value["headers"]
            .as_object()
            .is_some_and(|headers| !headers.is_empty());
        let credential_env = value["env"].as_object().is_some_and(|env| {
            env.keys().any(|key| {
                let key = key.to_ascii_uppercase();
                ["TOKEN", "SECRET", "PASSWORD", "KEY", "AUTH"]
                    .iter()
                    .any(|word| key.contains(word))
            })
        });
        if has_headers
            || credential_env
            || value.get("headersHelper").is_some()
            || value["url"]
                .as_str()
                .is_some_and(|url| url.contains(['@', '?', '#']))
            || redact(&text) != text
        {
            return Err(refused(format!(
                "Claude Code MCP server '{name}' uses inline credentials or a credential helper."
            )));
        }
        if let Some(fields) = value.as_object_mut() {
            fields.remove("disabled");
        }
        servers.insert(name.clone(), value);
    }
    let failure = || refused("Could not prepare the selected Claude Code MCP servers.");
    let mut file = NamedTempFile::new().map_err(|_| failure())?;
    serde_json::to_writer(file.as_file_mut(), &json!({ "mcpServers": servers }))
        .map_err(|_| failure())?;
    file.flush().map_err(|_| failure())?;
    let mut args = vec!["--allowedTools".to_owned()];
    args.extend(selected.iter().map(|name| format!("mcp__{name}__*")));
    Ok(McpInvocation {
        args,
        claude_config: Some(file),
    })
}

impl McpSelection {
    pub(crate) async fn prepare(
        &self,
        executable: &str,
        root: &Path,
        env: &BTreeMap<String, String>,
        read_only: bool,
    ) -> Result<McpInvocation, AgentError> {
        let selected = match self {
            Self::Codex(selected) | Self::Claude(selected) if !read_only => selected.as_slice(),
            _ => &[],
        };
        if let Some(name) = selected.iter().find(|name| !valid_name(name)) {
            return Err(refused(format!(
                "Invalid registered MCP server name '{name}'."
            )));
        }
        match self {
            Self::Claude(_) => claude_invocation(root, selected),
            Self::Codex(_) => {
                let registered = read_codex(executable, root, env).await?;
                for name in selected {
                    if !registered
                        .iter()
                        .any(|server| server.name == *name && server.enabled)
                    {
                        return Err(refused(format!(
                            "Codex MCP server '{name}' is missing or disabled."
                        )));
                    }
                }
                let mut args: Vec<String> = CODEX_MCP_FLAGS
                    .iter()
                    .map(|flag| (*flag).to_owned())
                    .collect();
                for server in registered {
                    if server.enabled && !selected.contains(&server.name) {
                        args.extend([
                            "-c".to_owned(),
                            format!("mcp_servers.{}.enabled=false", server.name),
                        ]);
                    }
                }
                Ok(McpInvocation {
                    args,
                    claude_config: None,
                })
            }
        }
    }
}
