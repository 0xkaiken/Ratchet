//! Antigravity CLI (`agy`): one JSON envelope with a terminal `status`.
//! Read-only (plan mode) only; the `--disable-slash-commands` clamp is
//! mandatory and asserted before any spawn.

use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use relay_domain::agent::{AgentError, AgentErrorKind};
use relay_domain::vocab::{ExecutionGrantKind, HarnessCapability};
use serde_json::Value;

use super::{decode_envelope, positive_int, uuid_or_none};
use crate::process::ProcessOutcome;
use crate::py;
use crate::runtime::{ExitSemantics, HarnessInfo, HarnessProfile, ParsedOutput, error};
use crate::sanitization::redact;

#[derive(Debug, Clone, Copy, Default)]
pub struct AntigravityCli;

const CAPABILITIES: &[HarnessCapability] = &[
    HarnessCapability::ReadOnlyAccess,
    HarnessCapability::StructuredOutput,
    HarnessCapability::SessionResume,
    HarnessCapability::ModelSelection,
    HarnessCapability::TokenUsageReporting,
];

const MIN_VERSION: (u64, u64, u64) = (1, 1, 9);
const MANDATORY_FLAG: &str = "--disable-slash-commands";
const HELP_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

const RESUME_REJECTED_SIGNATURES: &[&str] = &[
    "no conversation found",
    "conversation not found",
    "session not found",
    "unknown conversation",
    "conversation expired",
    "invalid conversation",
];

/// One `--help` probe per process lifetime, keyed by command.
static SUPPORT_CACHE: LazyLock<Mutex<HashMap<String, bool>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

static VERSION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+)(?:\.(\d+))?(?:\.(\d+))?").expect("version regex"));

fn version_tokens(version: Option<&str>) -> Option<(u64, u64, u64)> {
    let caps = VERSION_RE.captures(version.filter(|v| !v.is_empty())?)?;
    let part = |i: usize| {
        caps.get(i)
            .and_then(|m| m.as_str().parse::<u64>().ok())
            .unwrap_or(0)
    };
    Some((part(1), part(2), part(3)))
}

/// Fail-closed probe: a failed or timed-out `--help` counts as unsupported.
fn slash_clamp_supported(command: &str) -> bool {
    if let Some(cached) = SUPPORT_CACHE
        .lock()
        .ok()
        .and_then(|c| c.get(command).copied())
    {
        return cached;
    }
    let text = Command::new(command)
        .arg("--help")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .and_then(|mut child| {
            let started = Instant::now();
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if started.elapsed() < HELP_PROBE_TIMEOUT => {
                        std::thread::sleep(Duration::from_millis(20))
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                }
            }
            let output = child.wait_with_output().ok()?;
            Some(format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ))
        })
        .unwrap_or_default();
    let supported = text.contains(MANDATORY_FLAG);
    if let Ok(mut cache) = SUPPORT_CACHE.lock() {
        cache.insert(command.to_owned(), supported);
    }
    supported
}

impl HarnessProfile for AntigravityCli {
    fn name(&self) -> &'static str {
        "antigravity_cli"
    }

    fn command(&self) -> &'static str {
        "agy"
    }

    fn capabilities(&self) -> &'static [HarnessCapability] {
        CAPABILITIES
    }

    fn extra_conflict_variables(&self) -> &'static [&'static str] {
        &[
            "GOOGLE_GEMINI_BASE_URL",
            "GOOGLE_GENAI_USE_VERTEXAI",
            "GOOGLE_CLOUD_PROJECT",
        ]
    }

    fn invocation_argv(
        &self,
        info: &HarnessInfo,
        model: Option<&str>,
    ) -> Result<Vec<String>, AgentError> {
        let name = self.name();
        let version = info.version.as_deref();
        if version_tokens(version).is_none_or(|v| v < MIN_VERSION) {
            return Err(error(
                AgentErrorKind::Discovery,
                format!(
                    "{name}: agy {} predates the mandatory {MANDATORY_FLAG} clamp (need >= 1.1.9) — upgrade via 'agy update'",
                    version
                        .filter(|v| !v.is_empty())
                        .unwrap_or("of unknown version")
                ),
            ));
        }
        if !slash_clamp_supported(&info.executable) {
            return Err(error(
                AgentErrorKind::Discovery,
                format!(
                    "{name}: installed agy does not advertise {MANDATORY_FLAG} in its help output — upgrade via 'agy update' or pin a supported binary"
                ),
            ));
        }
        let mut argv: Vec<String> = [
            info.executable.as_str(),
            "--input-format",
            "text",
            "--output-format",
            "json",
            MANDATORY_FLAG,
        ]
        .map(str::to_owned)
        .to_vec();
        if let Some(model) = model.filter(|m| !m.is_empty()) {
            argv.extend(["--model".to_owned(), model.to_owned()]);
        }
        Ok(argv)
    }

    fn grant_arguments(&self, kind: ExecutionGrantKind) -> Result<Vec<String>, AgentError> {
        let name = self.name();
        match kind {
            ExecutionGrantKind::ReadOnly => Ok(vec!["--mode".to_owned(), "plan".to_owned()]),
            ExecutionGrantKind::WorkspaceWrite => Err(error(
                AgentErrorKind::UnsupportedCapability,
                format!(
                    "{name}: WORKSPACE_WRITE has no safe native translation — the CLI has no per-invocation clamp flag, so settings-side permissions.allow would govern Relay runs once vendor bug #548 is fixed (frozen-plan Q4: read-only-only ship until the vendor ships an invocation allowlist)"
                ),
            )),
            ExecutionGrantKind::WorkspaceWriteNetwork => Err(error(
                AgentErrorKind::UnsupportedCapability,
                format!(
                    "{name}: WORKSPACE_WRITE_NETWORK has no safe native translation (the only vendor unblock is --dangerously-skip-permissions, which C.5 forbids; container isolation guidance unchanged from P2.3) — refusing pre-spawn"
                ),
            )),
        }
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
        let status = match envelope.get("status") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            _ => {
                return Err(error(
                    AgentErrorKind::Output,
                    format!("{name}: result envelope carried no status"),
                ));
            }
        };
        if status != "SUCCESS" {
            let raw = envelope.get("error").map_or_else(String::new, py::str_of);
            let detail = redact(&py::prefix(&raw, 200));
            let detail = if detail.is_empty() {
                "no detail".to_owned()
            } else {
                detail
            };
            return Err(error(
                AgentErrorKind::Output,
                format!("{name}: harness reported failure (status={status}): {detail}"),
            ));
        }
        let Some(Value::String(response)) = envelope
            .get("response")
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
            output: response.clone(),
            input_tokens,
            output_tokens,
            session_ref: uuid_or_none(envelope.get("conversation_id")),
            tool_observations: Vec::new(),
        })
    }

    fn reports_session_ref(&self) -> bool {
        true
    }

    fn resume_arguments(&self, session_ref: &str) -> Result<Vec<String>, AgentError> {
        match uuid_or_none(Some(&Value::String(session_ref.to_owned()))) {
            Some(reference) => Ok(vec!["--conversation".to_owned(), reference]),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_floor() {
        assert_eq!(version_tokens(Some("1.2.3")), Some((1, 2, 3)));
        assert_eq!(version_tokens(Some("v1.1")), Some((1, 1, 0)));
        assert!(version_tokens(Some("1.1.8")).is_some_and(|v| v < MIN_VERSION));
        assert_eq!(version_tokens(None), None);
    }
}
