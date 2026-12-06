//! The one `run()` pipeline every harness adapter shares (reference
//! `relay/harness/runtime.py::HarnessAgent`):
//!
//! 1. grant resolution — profile grant → adapter default, translated to
//!    adapter flags (App. C.5); never spawns without one;
//! 2. capability gating (App. C.3);
//! 3. discovery — executable and best-effort version;
//! 4. child environment — strict allowlist (App. C.4);
//! 5. execution — prompt over stdin, deadline, tree guarantee (G2);
//! 6. normalization — exit semantics, adapter parsing, output cap.
//!
//! Every failure leaves as a sanitized [`AgentError`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use relay_domain::agent::{
    Agent, AgentError, AgentErrorKind, AgentRequest, AgentResponse, AgentSettings, BoxFuture,
    HarnessOptions, RunObservation, TokenUsage, ToolObservation,
};
use relay_domain::vocab::{BackendType, ExecutionGrantKind, HarnessCapability};

use crate::discovery::{describe_version, probe_version, resolve_executable};
use crate::env_policy::{DEFAULT_CONFLICT_VARIABLES, build_child_env, parent_env};
use crate::process::{DEFAULT_STREAM_LIMIT, LaunchSpec, ProcessOutcome, execute};
use crate::py;
use crate::sanitization::redact;

const DEFAULT_TIMEOUT_S: f64 = 300.0;
const STDERR_TAIL_CHARS: usize = 400;
/// Cap for transcript-derived output persisted inline.
pub const OUTPUT_TEXT_CAP_CHARS: usize = 200_000;

/// Adapter-profiled meaning of an exit code (App. C.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitSemantics {
    Ok,
    Usage,
    Auth,
    Transport,
    Unknown,
}

impl ExitSemantics {
    pub fn as_str(self) -> &'static str {
        match self {
            ExitSemantics::Ok => "ok",
            ExitSemantics::Usage => "usage",
            ExitSemantics::Auth => "auth",
            ExitSemantics::Transport => "transport",
            ExitSemantics::Unknown => "unknown",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            ExitSemantics::Auth => {
                "authentication failed at the harness — log in via the harness itself; Relay never handles credentials"
            }
            ExitSemantics::Usage => "harness rejected the invocation",
            ExitSemantics::Transport => "harness reported a transport problem",
            ExitSemantics::Ok | ExitSemantics::Unknown => "harness exited abnormally",
        }
    }
}

/// What an adapter parsed out of one transcript.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedOutput {
    pub output: String,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    /// Non-secret continuation handle, if the harness reported one.
    pub session_ref: Option<String>,
    pub tool_observations: Vec<ToolObservation>,
}

/// Facts from discovery an adapter may consult while composing argv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessInfo {
    pub executable: String,
    pub version: Option<String>,
}

pub fn error(kind: AgentErrorKind, message: impl Into<String>) -> AgentError {
    AgentError::new(kind, message)
}

/// The product-specific half of a harness adapter (App. C.1).
pub trait HarnessProfile: Send + Sync {
    fn name(&self) -> &'static str;
    /// Bare command name for PATH discovery.
    fn command(&self) -> &'static str;
    fn capabilities(&self) -> &'static [HarnessCapability];
    fn default_grant(&self) -> Option<ExecutionGrantKind> {
        Some(ExecutionGrantKind::ReadOnly)
    }
    /// Conflict variables beyond the cross-adapter set.
    fn extra_conflict_variables(&self) -> &'static [&'static str] {
        &[]
    }
    /// This adapter's deliberate self-whitelist from the conflict set.
    fn self_allowed_env(&self) -> &'static [&'static str] {
        &[]
    }
    /// Invocation head without grant flags; the prompt rides stdin.
    fn invocation_argv(
        &self,
        info: &HarnessInfo,
        model: Option<&str>,
    ) -> Result<Vec<String>, AgentError>;
    /// Adapter-translated restriction flags for one grant kind.
    fn grant_arguments(&self, kind: ExecutionGrantKind) -> Result<Vec<String>, AgentError>;
    fn grant_arguments_with_mcp(
        &self,
        _kind: ExecutionGrantKind,
        _config: &Path,
    ) -> Result<Vec<String>, AgentError> {
        Err(error(
            AgentErrorKind::UnsupportedCapability,
            "This harness cannot use an explicit MCP configuration.",
        ))
    }
    fn classify_exit(&self, exit_code: Option<i32>) -> ExitSemantics {
        if exit_code == Some(0) {
            ExitSemantics::Ok
        } else {
            ExitSemantics::Unknown
        }
    }
    fn parse_output(&self, stdout: &str, stderr: &str) -> Result<ParsedOutput, AgentError>;
    /// A recognized error envelope can explain a nonzero exit.
    fn reported_failure(&self, _stdout: &str) -> Option<AgentError> {
        None
    }
    /// Whether a parsed session reference may be persisted (profile opt-in
    /// is checked separately).
    fn reports_session_ref(&self) -> bool {
        false
    }
    /// Resume flags for a continuation handle; default: unsupported.
    fn resume_arguments(&self, _session_ref: &str) -> Result<Vec<String>, AgentError> {
        Err(error(
            AgentErrorKind::UnsupportedCapability,
            format!("{}: session resume is not supported", self.name()),
        ))
    }
    /// Positive identification that a failure was caused by the resume ref.
    fn resume_rejected(&self, _outcome: &ProcessOutcome) -> bool {
        false
    }
}

/// Reference `capabilities.ensure`.
fn ensure(declared: &[HarnessCapability], wanted: HarnessCapability) -> Result<(), AgentError> {
    if declared.contains(&wanted) {
        return Ok(());
    }
    let mut names: Vec<&str> = declared.iter().map(|c| c.as_str()).collect();
    names.sort_unstable();
    let listed = if names.is_empty() {
        "(none)".to_owned()
    } else {
        names.join(", ")
    };
    Err(error(
        AgentErrorKind::UnsupportedCapability,
        format!(
            "harness does not declare capability '{}' — declared: {listed}",
            wanted.as_str()
        ),
    ))
}

#[derive(Debug)]
pub struct HarnessAgent<P> {
    profile: P,
    settings: AgentSettings,
    options: Option<HarnessOptions>,
    workspace_root: PathBuf,
    mcp: Option<crate::mcp::McpSelection>,
}

impl<P: HarnessProfile> HarnessAgent<P> {
    pub fn new(
        profile: P,
        settings: AgentSettings,
        options: Option<HarnessOptions>,
        workspace_root: PathBuf,
    ) -> Self {
        HarnessAgent {
            profile,
            settings,
            options,
            workspace_root,
            mcp: None,
        }
    }

    pub fn with_mcp(mut self, selection: Option<crate::mcp::McpSelection>) -> Self {
        self.mcp = selection;
        self
    }

    /// Profile grant → adapter default, translated to flags and checked
    /// against the declared capabilities (reference `resolve_grant` +
    /// `check_grant_capabilities`).
    fn grant(&self) -> Result<(ExecutionGrantKind, Vec<String>), AgentError> {
        let name = self.profile.name();
        let kind = self
            .options
            .as_ref()
            .and_then(|o| o.grant)
            .or_else(|| self.profile.default_grant())
            .ok_or_else(|| {
                error(
                    AgentErrorKind::MissingExecutionGrant,
                    format!(
                        "{name}: no ExecutionGrant configured — relay.yaml 'harness.grant' or an adapter default is required before any run"
                    ),
                )
            })?;
        let grant_args = self.profile.grant_arguments(kind)?;
        let declared = self.profile.capabilities();
        if kind != ExecutionGrantKind::ReadOnly {
            ensure(declared, HarnessCapability::WorkspaceWrite)?;
        }
        if kind == ExecutionGrantKind::WorkspaceWriteNetwork {
            ensure(declared, HarnessCapability::NetworkAccess)?;
        }
        if kind == ExecutionGrantKind::ReadOnly {
            ensure(declared, HarnessCapability::ReadOnlyAccess)?;
        }
        Ok((kind, grant_args))
    }

    fn timeout_s(&self) -> f64 {
        self.options
            .as_ref()
            .map_or(DEFAULT_TIMEOUT_S, |o| o.timeout_seconds)
    }

    fn conflict_variables(&self) -> Vec<&'static str> {
        [
            DEFAULT_CONFLICT_VARIABLES,
            self.profile.extra_conflict_variables(),
        ]
        .concat()
    }

    fn failure_message(&self, prefix: &str, stderr: &str, semantics_hint: &str) -> String {
        let tail = py::suffix(&redact(stderr.trim()), STDERR_TAIL_CHARS);
        let detail = if tail.is_empty() {
            String::new()
        } else {
            format!("; stderr tail: {tail}")
        };
        format!(
            "{}: {prefix} ({semantics_hint}){detail}",
            self.profile.name()
        )
    }

    async fn run_inner(&self, request: &AgentRequest) -> Result<AgentResponse, AgentError> {
        let name = self.profile.name();

        // 1) grant: profile → adapter default, translated to flags
        // 2) a grant never exceeds the declared capabilities
        let (grant, mut grant_args) = self.grant()?;
        let declared = self.profile.capabilities();

        // 3) discovery
        let resolved = resolve_executable(
            self.options
                .as_ref()
                .and_then(|o| o.executable_path.as_deref()),
            self.profile.command(),
        )?;
        let (clean, _raw) = probe_version(&resolved.command).await;
        let info = HarnessInfo {
            executable: resolved.command.clone(),
            version: describe_version(clean.as_deref()),
        };

        // 4) argv: invocation · extra_args · grant flags · resume flags
        let mut argv = self
            .profile
            .invocation_argv(&info, self.settings.model.as_deref())?;
        if let Some(options) = &self.options {
            argv.extend(options.extra_args.iter().cloned());
        }
        std::fs::create_dir_all(&self.workspace_root).map_err(|_| {
            error(
                AgentErrorKind::Launch,
                format!("{name}: cannot prepare working directory"),
            )
        })?;
        let mut env = build_child_env(
            &parent_env(),
            &self.conflict_variables(),
            self.profile.self_allowed_env(),
        );
        env.insert("PYTHONIOENCODING".to_owned(), "utf-8".to_owned());
        env.insert("PYTHONUTF8".to_owned(), "1".to_owned());

        let mcp = match &self.mcp {
            Some(selection) => {
                selection
                    .prepare(
                        &info.executable,
                        &self.workspace_root,
                        &env,
                        grant == ExecutionGrantKind::ReadOnly,
                    )
                    .await?
            }
            None => crate::mcp::McpInvocation::default(),
        };
        if let Some(config) = &mcp.claude_config {
            grant_args = self
                .profile
                .grant_arguments_with_mcp(grant, config.path())?;
        }
        argv.extend(grant_args);
        argv.extend(mcp.args.iter().cloned());
        if let Some(reference) = &request.resume_session_ref {
            if reference.is_empty() {
                return Err(error(
                    AgentErrorKind::UnsupportedCapability,
                    format!(
                        "{name}: invalid session reference {}",
                        py::repr_str(reference)
                    ),
                ));
            }
            ensure(declared, HarnessCapability::SessionResume)?;
            argv.extend(self.profile.resume_arguments(reference)?);
        }

        // 5) execution
        let timeout_s = self.timeout_s();
        let spec = LaunchSpec {
            argv,
            cwd: self.workspace_root.clone(),
            env,
            timeout: Duration::from_secs_f64(timeout_s.max(0.0)),
            output_limit: DEFAULT_STREAM_LIMIT,
            stdin_data: Some(request.prompt.as_bytes().to_vec()),
        };
        let outcome = execute(&spec).await.map_err(|_| {
            error(
                AgentErrorKind::Launch,
                format!("{name}: could not launch the harness process"),
            )
        })?;
        if outcome.timed_out {
            return Err(error(
                AgentErrorKind::Timeout,
                format!(
                    "{name}: exceeded {}s deadline — terminated including descendant processes",
                    py::format_g(timeout_s)
                ),
            ));
        }

        // 6) normalization
        let semantics = self.profile.classify_exit(outcome.exit_code);
        let resume_sent = request.resume_session_ref.is_some();
        if semantics != ExitSemantics::Ok {
            let code = outcome
                .exit_code
                .map_or_else(|| "None".to_owned(), |c| c.to_string());
            if resume_sent && self.profile.resume_rejected(&outcome) {
                return Err(error(
                    AgentErrorKind::SessionResumeUnavailable,
                    format!(
                        "{name}: the supplied session continuation reference was rejected by the harness (exit={code}, semantics={}) — falling back is the caller's one-time decision",
                        semantics.as_str()
                    ),
                ));
            }
            if let Some(err) = self.profile.reported_failure(&outcome.stdout.text) {
                return Err(err);
            }
            return Err(error(
                AgentErrorKind::Output,
                self.failure_message(
                    semantics.hint(),
                    &outcome.stderr.text,
                    &format!("exit={code}, semantics={}", semantics.as_str()),
                ),
            ));
        }

        let parsed = match self
            .profile
            .parse_output(&outcome.stdout.text, &outcome.stderr.text)
        {
            Ok(parsed) => parsed,
            Err(err) if resume_sent && self.profile.resume_rejected(&outcome) => {
                let _ = err;
                return Err(error(
                    AgentErrorKind::SessionResumeUnavailable,
                    format!(
                        "{name}: the supplied session continuation reference was rejected by the harness (error envelope)"
                    ),
                ));
            }
            Err(err) => return Err(err),
        };

        let mut output = parsed.output;
        if output.chars().count() > OUTPUT_TEXT_CAP_CHARS {
            output = py::prefix(&output, OUTPUT_TEXT_CAP_CHARS) + "\n…[output truncated by Relay]";
        }
        let usage = (parsed.input_tokens.is_some() || parsed.output_tokens.is_some()).then_some(
            TokenUsage {
                input_tokens: parsed.input_tokens,
                output_tokens: parsed.output_tokens,
                cost_usd: None,
            },
        );
        let persist = self.options.as_ref().is_some_and(|o| o.persist_session_ref);
        let observation = RunObservation {
            resolved_model: None,
            adapter_version: info.version,
            backend: Some("harness".to_owned()),
            external_session_ref: if persist && self.profile.reports_session_ref() {
                parsed.session_ref
            } else {
                None
            },
        };
        Ok(AgentResponse {
            agent: name.to_owned(),
            role: request.role,
            output,
            usage,
            observation: Some(observation),
            tool_observations: parsed.tool_observations,
        })
    }
}

impl<P: HarnessProfile> Agent for HarnessAgent<P> {
    fn name(&self) -> &'static str {
        self.profile.name()
    }

    fn backend(&self) -> BackendType {
        BackendType::Harness
    }

    fn capabilities(&self) -> Vec<HarnessCapability> {
        self.profile.capabilities().to_vec()
    }

    fn resolve_grant(&self) -> Option<Result<ExecutionGrantKind, AgentError>> {
        Some(self.grant().map(|(kind, _)| kind))
    }

    fn persists_session_ref(&self) -> bool {
        self.options.as_ref().is_some_and(|o| o.persist_session_ref)
    }

    fn resume_arguments(&self, session_ref: &str) -> Result<Vec<String>, AgentError> {
        self.profile.resume_arguments(session_ref)
    }

    fn run<'a>(
        &'a self,
        request: &'a AgentRequest,
    ) -> BoxFuture<'a, Result<AgentResponse, AgentError>> {
        Box::pin(self.run_inner(request))
    }
}
