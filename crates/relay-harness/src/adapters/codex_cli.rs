//! Codex CLI (`codex exec --json -`): JSONL event stream; success requires a
//! `turn.completed` terminator and at least one final agent message.

use relay_domain::agent::{AgentError, AgentErrorKind, ToolObservation};
use relay_domain::vocab::{ExecutionGrantKind, HarnessCapability};
use serde_json::Value;

use super::positive_int;
use crate::py;
use crate::runtime::{HarnessInfo, HarnessProfile, ParsedOutput, error};
use crate::sanitization::redact;

#[derive(Debug, Clone, Copy, Default)]
pub struct CodexCli;

const CAPABILITIES: &[HarnessCapability] = &[
    HarnessCapability::ReadOnlyAccess,
    HarnessCapability::WorkspaceWrite,
    HarnessCapability::ShellExecution,
    HarnessCapability::GitOperations,
    HarnessCapability::ToolEventStream,
    HarnessCapability::TokenUsageReporting,
    HarnessCapability::ModelSelection,
    HarnessCapability::StructuredOutput,
];

impl HarnessProfile for CodexCli {
    fn name(&self) -> &'static str {
        "codex_cli"
    }

    fn command(&self) -> &'static str {
        "codex"
    }

    fn capabilities(&self) -> &'static [HarnessCapability] {
        CAPABILITIES
    }

    fn extra_conflict_variables(&self) -> &'static [&'static str] {
        &["CODEX_API_KEY", "CODEX_HOME"]
    }

    fn self_allowed_env(&self) -> &'static [&'static str] {
        &["CODEX_HOME"]
    }

    fn invocation_argv(
        &self,
        info: &HarnessInfo,
        model: Option<&str>,
    ) -> Result<Vec<String>, AgentError> {
        let mut argv = vec![
            info.executable.clone(),
            "exec".into(),
            "--json".into(),
            "-".into(),
        ];
        if let Some(model) = model.filter(|m| !m.is_empty()) {
            argv.extend(["--model".to_owned(), model.to_owned()]);
        }
        Ok(argv)
    }

    fn grant_arguments(&self, kind: ExecutionGrantKind) -> Result<Vec<String>, AgentError> {
        let args: &[&str] = match kind {
            ExecutionGrantKind::ReadOnly => &["--sandbox", "read-only"],
            ExecutionGrantKind::WorkspaceWrite => &["--sandbox", "workspace-write"],
            ExecutionGrantKind::WorkspaceWriteNetwork => &[
                "--sandbox",
                "workspace-write",
                "-c",
                "sandbox_workspace_write.network_access=true",
            ],
        };
        Ok(args.iter().map(|a| (*a).to_owned()).collect())
    }

    fn parse_output(&self, stdout: &str, _stderr: &str) -> Result<ParsedOutput, AgentError> {
        let name = self.name();
        let undecodable = || {
            error(
                AgentErrorKind::Output,
                format!("{name}: harness output could not be decoded"),
            )
        };
        let mut finals: Vec<String> = Vec::new();
        let mut observations = Vec::new();
        let mut input_tokens = None;
        let mut output_tokens = None;
        let mut turn_completed = false;

        for line in py::splitlines(stdout) {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Ok(Value::Object(event)) = serde_json::from_str::<Value>(line) else {
                return Err(undecodable());
            };
            match event.get("type").and_then(Value::as_str) {
                Some("turn.completed") => {
                    turn_completed = true;
                    if let Some(Value::Object(usage)) = event.get("usage") {
                        input_tokens = positive_int(usage.get("input_tokens"));
                        output_tokens = positive_int(usage.get("output_tokens"));
                    }
                }
                Some("turn.failed") => {
                    let detail = match event.get("error") {
                        Some(Value::Object(err)) => err
                            .get("message")
                            .cloned()
                            .unwrap_or(Value::String(String::new())),
                        _ => Value::String(String::new()),
                    };
                    let detail = if py::truthy(&detail) {
                        py::prefix(&py::str_of(&detail), 200)
                    } else {
                        "turn failed".to_owned()
                    };
                    return Err(error(
                        AgentErrorKind::Output,
                        format!("{name}: harness turn failed: {detail}"),
                    ));
                }
                Some("error") => {
                    let detail = match event.get("message") {
                        Some(Value::String(s)) => py::prefix(s, 200),
                        _ => String::new(),
                    };
                    let what = if detail.is_empty() {
                        "an error event".to_owned()
                    } else {
                        format!("error: {detail}")
                    };
                    return Err(error(
                        AgentErrorKind::Output,
                        format!("{name}: harness reported {what}"),
                    ));
                }
                Some("item.completed") => {
                    let Some(Value::Object(item)) = event.get("item") else {
                        continue;
                    };
                    let id = py::prefix(
                        &py::str_of(item.get("id").unwrap_or(&Value::String(String::new()))),
                        120,
                    );
                    match item.get("type") {
                        Some(Value::String(t)) if t == "agent_message" => {
                            if let Some(Value::String(text)) = item.get("text")
                                && !text.is_empty()
                            {
                                finals.push(text.clone());
                            }
                        }
                        Some(Value::String(t)) if t == "command_execution" => {
                            let command = item
                                .get("command")
                                .filter(|v| py::truthy(v))
                                .map(py::str_of)
                                .unwrap_or_default();
                            let command = redact(&py::prefix(&command, 200));
                            observations.push(ToolObservation {
                                kind: "shell".to_owned(),
                                summary: id,
                                command: (!command.is_empty()).then_some(command),
                            });
                        }
                        other => {
                            let kind = match other {
                                Some(v) if py::truthy(v) => py::str_of(v),
                                _ => "unknown".to_owned(),
                            };
                            observations.push(ToolObservation {
                                kind: py::prefix(&kind, 60),
                                summary: id,
                                command: None,
                            });
                        }
                    }
                }
                _ => {}
            }
        }

        if !turn_completed {
            return Err(error(
                AgentErrorKind::Output,
                format!("{name}: harness stream ended without a completed turn"),
            ));
        }
        if finals.is_empty() {
            return Err(error(
                AgentErrorKind::Output,
                format!("{name}: harness produced no final agent message"),
            ));
        }
        Ok(ParsedOutput {
            output: finals.join("\n"),
            input_tokens,
            output_tokens,
            session_ref: None,
            tool_observations: observations,
        })
    }
}
