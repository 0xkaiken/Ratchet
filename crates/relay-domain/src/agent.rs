//! The transport-neutral agent contract (SPEC §7, App. B.2): what one run
//! receives and returns, and how it fails. Adapters in `relay-harness` and
//! `relay-providers` implement [`Agent`]; the engine only sees this trait.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use crate::vocab::{AgentRole, BackendType, ExecutionGrantKind, HarnessCapability};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Everything one agent run needs (reference `AgentRequest`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRequest {
    pub prompt: String,
    pub role: AgentRole,
    pub task_id: Option<String>,
    pub room_id: Option<String>,
    /// Non-secret session continuation handle (`metadata["resume_session_ref"]`).
    pub resume_session_ref: Option<String>,
}

impl AgentRequest {
    pub fn new(prompt: impl Into<String>, role: AgentRole) -> AgentRequest {
        AgentRequest {
            prompt: prompt.into(),
            role,
            task_id: None,
            room_id: None,
            resume_session_ref: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TokenUsage {
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cost_usd: Option<f64>,
}

/// Facts a backend reported about its own execution (App. C.6).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunObservation {
    pub resolved_model: Option<String>,
    pub adapter_version: Option<String>,
    pub backend: Option<String>,
    pub external_session_ref: Option<String>,
}

/// One provider-neutral tool event (App. C.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolObservation {
    pub kind: String,
    pub summary: String,
    pub command: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentResponse {
    /// Adapter name that produced the response.
    pub agent: String,
    pub role: AgentRole,
    pub output: String,
    pub usage: Option<TokenUsage>,
    pub observation: Option<RunObservation>,
    pub tool_observations: Vec<ToolObservation>,
}

/// The typed failure family (reference `AgentError` and subclasses). The
/// message is the sanitized, persistable text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentErrorKind {
    Generic,
    NotConfigured,
    UnsupportedCapability,
    MissingExecutionGrant,
    Discovery,
    Launch,
    Output,
    SessionResumeUnavailable,
    Timeout,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentError {
    pub kind: AgentErrorKind,
    pub message: String,
}

impl AgentError {
    pub fn new(kind: AgentErrorKind, message: impl Into<String>) -> AgentError {
        AgentError {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AgentError {}

/// Every provider adapter (SPEC §7).
pub trait Agent: Send + Sync {
    /// Adapter name, e.g. `openai`, `codex_cli` (recorded as `Run.agent`).
    fn name(&self) -> &'static str;
    fn backend(&self) -> BackendType;
    /// Declared harness capabilities (App. C.3); API agents declare none.
    fn capabilities(&self) -> Vec<HarnessCapability> {
        Vec::new()
    }
    /// Whether the agent's profile opts into persisting its harness session
    /// handle (`persist_session_ref`); API agents never do.
    fn persists_session_ref(&self) -> bool {
        false
    }
    /// The adapter's own shape check of a session continuation handle,
    /// returning its resume flags.
    fn resume_arguments(&self, _session_ref: &str) -> Result<Vec<String>, AgentError> {
        Err(AgentError::new(
            AgentErrorKind::UnsupportedCapability,
            format!("{}: session resume is not supported", self.name()),
        ))
    }
    /// The adapter's effective execution grant (profile grant, else its
    /// default), checked against its declared capabilities; `None` for
    /// agents without grants (API agents).
    fn resolve_grant(&self) -> Option<Result<ExecutionGrantKind, AgentError>> {
        None
    }
    /// Execute exactly one run. Failures are returned, never panicked.
    fn run<'a>(
        &'a self,
        request: &'a AgentRequest,
    ) -> BoxFuture<'a, Result<AgentResponse, AgentError>>;
}

/// Non-secret facts an adapter needs (reference `AgentSettings`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSettings {
    pub adapter: String,
    pub model: Option<String>,
    pub base_url: Option<String>,
    /// Name of the environment variable holding the API key.
    pub api_key_env: String,
}

/// A harness agent's non-secret invocation profile (reference
/// `HarnessAgentConfig`).
#[derive(Debug, Clone, PartialEq)]
pub struct HarnessOptions {
    pub executable_path: Option<String>,
    pub extra_args: Vec<String>,
    pub timeout_seconds: f64,
    pub grant: Option<ExecutionGrantKind>,
    pub auth_probe: bool,
    pub persist_session_ref: bool,
}

impl Default for HarnessOptions {
    fn default() -> HarnessOptions {
        HarnessOptions {
            executable_path: None,
            extra_args: Vec::new(),
            timeout_seconds: 300.0,
            grant: None,
            auth_probe: true,
            persist_session_ref: false,
        }
    }
}
