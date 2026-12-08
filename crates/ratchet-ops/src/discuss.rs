//! `discuss` and `inspect-discussion` (reference `ratchet/cli/discussions.py`,
//! P5.4): a bounded discussion runs in a dedicated, workspace-linked Room
//! with configured role bindings; its view is rebuilt from the ledger.

use std::path::Path;

use ratchet_config::protocols::{bundled_debate, load_protocol};
use ratchet_config::{WorkspaceLayout, identity_key, load_config};
use ratchet_domain::protocol::ParticipantConfig;
use ratchet_domain::vocab::{AgentRole, BackendType};
use ratchet_domain::{Workspace, new_id};
use ratchet_engine::discussion::{
    DiscussionView, LookupError, build_discussion_view, resolve_execution,
};
use ratchet_engine::protocol_runner::{
    PrepareError, ProtocolBindingSource, ProtocolRunner, ProtocolSpec, StopReason,
};
use ratchet_engine::rooms::{NewRoom, create_room};
use ratchet_store::{Store, StoreError, rooms};

use crate::agents::{build_agent, resolve_settings};
use crate::tasks::{ConfigAgentFactory, agent_config, policy_gate};
use crate::{Env, OpsError};

const OPEN_FAILED: &str = "Cannot open discussion: check workspace initialization, execution ID, \
    protocol YAML, and compatible roles: bindings in ratchet.yaml.";
const INSPECT_FAILED: &str =
    "Cannot inspect discussion: initialize the workspace and use an exact ID or unique prefix.";
const POLICY_REFUSED: &str = "Protocol request/reply types are not permitted by communication \
    policy. Review the protocol and communication settings before starting.";

/// A rendered discussion and the command's exit code.
#[derive(Debug, Clone)]
pub struct DiscussOutcome {
    pub view: DiscussionView,
    pub exit_code: u8,
}

fn failed(code: &str, message: &str, exit_code: u8) -> DiscussOutcome {
    DiscussOutcome {
        view: DiscussionView::error(code, message),
        exit_code,
    }
}

/// `urlsplit` userinfo, query or fragment: none of them can be certified
/// non-secret.
fn endpoint_carries_secrets(url: &str) -> bool {
    let (rest, fragment) = url.split_once('#').unwrap_or((url, ""));
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let netloc = rest
        .split_once("//")
        .map_or("", |(_, after)| after.split('/').next().unwrap_or_default());
    netloc.contains('@') || !query.is_empty() || !fragment.is_empty()
}

impl ProtocolBindingSource for ConfigAgentFactory<'_> {
    /// Allowlisted effective configuration for read-only protocol delivery:
    /// no discovery, auth probes, raw arguments or environment dump.
    fn protocol_participant(&self, role: AgentRole) -> Result<ParticipantConfig, String> {
        let Some((_, name)) = self.config.roles.iter().find(|(r, _)| r == role.as_str()) else {
            return Err("protocol role is not configured".to_owned());
        };
        let cfg = agent_config(self.config, name).map_err(|e| e.to_string())?;
        let settings = resolve_settings(None, self.env, Some(cfg));
        let agent = build_agent(name, &settings, cfg, self.root).map_err(|e| e.to_string())?;
        let endpoint = match cfg.backend {
            BackendType::Api => settings.base_url.clone(),
            BackendType::Runner => None,
        };
        if endpoint.as_deref().is_some_and(endpoint_carries_secrets) {
            return Err(
                "protocol endpoint requires a non-secret URL without userinfo/query/fragment"
                    .to_owned(),
            );
        }
        let profile = match cfg.backend {
            BackendType::Runner => Some(cfg.runner.clone().unwrap_or_default()),
            BackendType::Api => None,
        };
        if profile.as_ref().is_some_and(|p| !p.extra_args.is_empty()) {
            return Err(
                "protocol participant cannot project arbitrary runner extra_args".to_owned(),
            );
        }
        Ok(ParticipantConfig {
            agent: name.clone(),
            backend: cfg.backend,
            adapter: settings.adapter.clone(),
            model: settings.model.clone(),
            endpoint,
            executable: profile.as_ref().and_then(|p| p.executable_path.clone()),
            timeout: profile.as_ref().map(|p| p.timeout_seconds),
            auth_probe: profile.as_ref().map(|p| p.auth_probe),
            capabilities: agent.capabilities(),
            grant: profile.as_ref().map(|_| "read_only".to_owned()),
            workspace_root: profile
                .as_ref()
                .map(|_| self.root.to_string_lossy().into_owned()),
        })
    }
}

fn open_db(root: &Path) -> Option<Store> {
    let layout = WorkspaceLayout::new(root);
    if !layout.db_path.exists() {
        return None;
    }
    Store::open(&layout.db_path).ok()
}

fn exit_code(reason: StopReason) -> u8 {
    match reason {
        StopReason::Complete => 0,
        StopReason::DeliveryPending => 3,
        _ => 1,
    }
}

/// `ratchet discuss "topic" [--protocol PATH]` or `ratchet discuss --resume ID`.
pub async fn discuss(
    root: &Path,
    env: &dyn Env,
    topic: Option<&str>,
    protocol: Option<&Path>,
    resume: Option<&str>,
) -> Result<DiscussOutcome, OpsError> {
    let blank = topic.is_none_or(ratchet_domain::pytext::is_blank);
    if (resume.is_some() && (topic.is_some() || protocol.is_some())) || (resume.is_none() && blank)
    {
        return Ok(failed(
            "usage",
            "Supply a topic, or --resume without a topic or --protocol.",
            2,
        ));
    }
    let Ok(config) = load_config(root) else {
        return Ok(failed("invalid_input", OPEN_FAILED, 1));
    };
    let Some(mut store) = open_db(root) else {
        return Ok(failed("invalid_input", OPEN_FAILED, 1));
    };
    let factory = ConfigAgentFactory {
        config: &config,
        env,
        root,
        model_override: None,
    };
    let gate = policy_gate(&config);
    let runner = ProtocolRunner {
        factory: &factory,
        bindings: &factory,
        gate: &gate,
    };

    let execution = match resume {
        Some(selector) => match resolve_execution(store.conn(), selector) {
            Ok(execution) => execution,
            Err(LookupError::NotFound(message)) => return Ok(failed("invalid_input", &message, 1)),
            Err(LookupError::Store(err)) => return Err(err.into()),
        },
        None => {
            let topic = topic.unwrap_or_default();
            let definition = match protocol {
                Some(path) => match load_protocol(path) {
                    Ok(definition) => definition,
                    Err(_) => return Ok(failed("invalid_input", OPEN_FAILED, 1)),
                },
                None => bundled_debate(),
            };
            let missing: Vec<&str> = definition
                .participants
                .iter()
                .map(|p| p.role.as_str())
                .filter(|role| !config.roles.iter().any(|(r, _)| r == role))
                .collect();
            if !missing.is_empty() {
                return Ok(failed(
                    "invalid_input",
                    &format!(
                        "Add roles: bindings in ratchet.yaml for: {}",
                        missing.join(", ")
                    ),
                    1,
                ));
            }
            let Some(workspace) = workspace(&store, root)? else {
                return Ok(failed(
                    "invalid_input",
                    "Workspace not initialized; run ratchet init first.",
                    1,
                ));
            };
            let bindings: Vec<(String, String)> = definition
                .participants
                .iter()
                .filter_map(|p| {
                    config
                        .roles
                        .iter()
                        .find(|(r, _)| r == p.role.as_str())
                        .cloned()
                })
                .collect();
            let room_id = new_id();
            let spec = ProtocolSpec {
                definition: &definition,
                execution_key: new_id(),
                topic: topic.to_owned(),
                room_id: Some(room_id.clone()),
                task_id: None,
            };
            let execution = match runner.prepare(&spec) {
                Ok(execution) => execution,
                Err(PrepareError::Policy(_)) => {
                    return Ok(failed("policy_refused", POLICY_REFUSED, 1));
                }
                Err(PrepareError::Input(_)) => return Ok(failed("invalid_input", OPEN_FAILED, 1)),
            };
            let known: Vec<String> = config.agents.iter().map(|(n, _)| n.clone()).collect();
            let name: String = topic.chars().take(200).collect();
            let created = create_room(
                &mut store,
                &workspace,
                &NewRoom {
                    name: &name,
                    bindings: &bindings,
                    known_agents: &known,
                    disambiguate_name: true,
                    room_id: Some(room_id),
                    attached_execution: Some(&execution),
                },
            );
            match created {
                Ok(_) => {}
                Err(ratchet_engine::rooms::RoomError::Store(err)) => return Err(err.into()),
                Err(_) => return Ok(failed("invalid_input", OPEN_FAILED, 1)),
            }
            execution
        }
    };
    let result = runner.resume(&mut store, &execution.id).await?;
    let view = build_discussion_view(store.conn(), &execution)?;
    Ok(DiscussOutcome {
        view,
        exit_code: exit_code(result.stop_reason),
    })
}

fn workspace(store: &Store, root: &Path) -> Result<Option<Workspace>, OpsError> {
    let key = identity_key(root)
        .map_err(|e| OpsError::Io(format!("cannot resolve workspace path: {e}")))?;
    Ok(store.workspace_for_identity(&key)?)
}

/// `ratchet inspect-discussion ID`: persisted records only; nothing is
/// invoked or recovered.
pub fn inspect_discussion(root: &Path, selector: &str) -> Result<DiscussOutcome, OpsError> {
    let Some(store) = open_db(root) else {
        return Ok(failed("invalid_input", INSPECT_FAILED, 1));
    };
    let execution = match resolve_execution(store.conn(), selector) {
        Ok(execution) => execution,
        Err(LookupError::NotFound(message)) => return Ok(failed("invalid_input", &message, 1)),
        Err(LookupError::Store(err)) => return Err(err.into()),
    };
    let view = build_discussion_view(store.conn(), &execution)?;
    let exit_code = u8::from(view.error.is_some());
    Ok(DiscussOutcome { view, exit_code })
}

/// Views of the five most recent discussions, newest first.
pub(crate) fn recent_discussions(store: &Store) -> Result<Vec<DiscussionView>, StoreError> {
    rooms::recent_executions(store.conn(), 5)?
        .iter()
        .map(|execution| build_discussion_view(store.conn(), execution))
        .collect()
}
