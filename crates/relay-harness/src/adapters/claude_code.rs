//! Claude Code (`claude -p --output-format json`): one result envelope; an
//! exact built-in tool allowlist per grant and MCP closed from both sides.

use std::path::Path;

use relay_domain::agent::{AgentError, AgentErrorKind};
use relay_domain::vocab::{ExecutionGrantKind, HarnessCapability};
use serde_json::Value;

use super::{decode_envelope, positive_int, uuid_or_none};
use crate::process::ProcessOutcome;
use crate::py;
use crate::runtime::{ExitSemantics, HarnessInfo, HarnessProfile, ParsedOutput, error};
use crate::sanitization::redact;

#[derive(Debug, Clone, Copy, Default)]
pub struct ClaudeCode;

const CAPABILITIES: &[HarnessCapability] = &[
    HarnessCapability::ReadOnlyAccess,
    HarnessCapability::WorkspaceWrite,
    HarnessCapability::ModelSelection,
    HarnessCapability::StructuredOutput,
    HarnessCapability::SessionResume,
    HarnessCapability::TokenUsageReporting,
];

const RESUME_REJECTED_SIGNATURES: &[&str] = &[
    "no conversation found",
    "conversation not found",
    "session not found",
    "unknown session",
    "session expired",
    "invalid session",
];

/// Windows npm/ps1 shims need an interpreter; everything else execs directly.
fn launchable_command(command: &str) -> Vec<String> {
    if !cfg!(windows) {
        return vec![command.to_owned()];
    }
    let suffix = Path::new(command)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match suffix.as_str() {
        "cmd" | "bat" => vec!["cmd.exe".into(), "/c".into(), command.to_owned()],
        "ps1" => vec![
            "powershell.exe".into(),
            "-NoProfile".into(),
            "-ExecutionPolicy".into(),
            "Bypass".into(),
            "-File".into(),
            command.to_owned(),
        ],
        _ => vec![command.to_owned()],
    }
}

impl HarnessProfile for ClaudeCode {
    fn name(&self) -> &'static str {
        "claude_code"
    }

    fn command(&self) -> &'static str {
        "claude"
    }

    fn capabilities(&self) -> &'static [HarnessCapability] {
        CAPABILITIES
    }

    fn extra_conflict_variables(&self) -> &'static [&'static str] {
        &["CLAUDE_CODE_OAUTH_TOKEN"]
    }

    fn invocation_argv(
        &self,
        info: &HarnessInfo,
        model: Option<&str>,
    ) -> Result<Vec<String>, AgentError> {
        let mut argv = launchable_command(&info.executable);
        argv.extend(["-p", "--output-format", "json"].map(str::to_owned));
        if let Some(model) = model.filter(|m| !m.is_empty()) {
            argv.extend(["--model".to_owned(), model.to_owned()]);
        }
        Ok(argv)
    }

    fn grant_arguments(&self, kind: ExecutionGrantKind) -> Result<Vec<String>, AgentError> {
        let (mode, tools) = match kind {
            ExecutionGrantKind::ReadOnly => ("default", "Read,Grep,Glob"),
            ExecutionGrantKind::WorkspaceWrite => {
                ("acceptEdits", "Read,Grep,Glob,Edit,Write,NotebookEdit")
            }
            ExecutionGrantKind::WorkspaceWriteNetwork => {
                return Err(error(
                    AgentErrorKind::UnsupportedCapability,
                    format!(
                        "{}: WORKSPACE_WRITE_NETWORK has no safe native translation (vendor guidance requires container isolation) — refusing pre-spawn; provide your own sandboxed invocation via harness.extra_args if you accept full responsibility",
                        self.name()
                    ),
                ));
            }
        };
        Ok([
            "--safe-mode",
            "--permission-mode",
            mode,
            "--tools",
            tools,
            "--disallowedTools",
            "mcp__*",
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
        ]
        .map(str::to_owned)
        .to_vec())
    }

    fn classify_exit(&self, exit_code: Option<i32>) -> ExitSemantics {
        match exit_code {
            Some(0) => ExitSemantics::Ok,
            Some(143) => ExitSemantics::Transport,
            _ => ExitSemantics::Unknown,
        }
    }

    fn parse_output(&self, stdout: &str, _stderr: &str) -> Result<ParsedOutput, AgentError> {
        let name = self.name();
        let envelope = decode_envelope(name, stdout)?;

        match envelope.get("type") {
            None | Some(Value::Null) => {}
            Some(Value::String(t)) if t == "result" => {}
            Some(other) => {
                return Err(error(
                    AgentErrorKind::Output,
                    format!("{name}: unexpected envelope type {}", py::repr(other)),
                ));
            }
        }

        let is_error = envelope.get("is_error").is_some_and(py::truthy);
        let subtype = envelope.get("subtype").map_or_else(String::new, py::str_of);
        if is_error || subtype.starts_with("error") {
            let result = envelope.get("result").map_or_else(String::new, py::str_of);
            let detail = redact(&py::prefix(&result, 200));
            let detail = if detail.is_empty() {
                "no detail".to_owned()
            } else {
                detail
            };
            return Err(error(
                AgentErrorKind::Output,
                format!("{name}: harness reported failure: {detail}"),
            ));
        }

        let Some(Value::String(result)) = envelope
            .get("result")
            .filter(|r| matches!(r, Value::String(s) if !s.trim().is_empty()))
        else {
            return Err(error(
                AgentErrorKind::Output,
                format!("{name}: result envelope carried no text"),
            ));
        };
        let (input_tokens, output_tokens) = match envelope.get("usage") {
            Some(Value::Object(usage)) => (
                positive_int(usage.get("input_tokens")),
                positive_int(usage.get("output_tokens")),
            ),
            _ => (None, None),
        };
        Ok(ParsedOutput {
            output: result.clone(),
            input_tokens,
            output_tokens,
            session_ref: uuid_or_none(envelope.get("session_id")),
            tool_observations: Vec::new(),
        })
    }

    fn reports_session_ref(&self) -> bool {
        true
    }

    fn resume_arguments(&self, session_ref: &str) -> Result<Vec<String>, AgentError> {
        match uuid_or_none(Some(&Value::String(session_ref.to_owned()))) {
            Some(reference) => Ok(vec!["--resume".to_owned(), reference]),
            None => Err(error(
                AgentErrorKind::UnsupportedCapability,
                format!(
                    "{}: invalid session reference {} — expected a UUID",
                    self.name(),
                    py::repr_str(session_ref)
                ),
            )),
        }
    }

    fn resume_rejected(&self, outcome: &ProcessOutcome) -> bool {
        let blob = format!("{}\n{}", outcome.stdout.text, outcome.stderr.text).to_lowercase();
        RESUME_REJECTED_SIGNATURES
            .iter()
            .any(|sig| blob.contains(sig))
    }
}
