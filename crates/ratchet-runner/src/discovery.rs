//! Executable discovery and version probing (reference
//! `ratchet/runner/discovery.py`, App. C.2). Failure messages name only the
//! executable, never a full path (usernames must not leak).

use std::path::{Path, PathBuf};
use std::time::Duration;

use ratchet_domain::agent::{AgentError, AgentErrorKind};

use crate::env_policy::parent_env;
use crate::process::{DEFAULT_STREAM_LIMIT, LaunchSpec, execute};
use crate::py;
use crate::sanitization::redact;

const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const VERSION_RAW_CAP_CHARS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedExecutable {
    /// What gets executed (a path, or the bare command found on PATH).
    pub command: String,
    /// `explicit_path`, `search_paths` or `PATH`.
    pub source: &'static str,
}

/// Python `os.path.expanduser` for a leading `~`.
fn expanduser(path: &str) -> PathBuf {
    let rest = if path == "~" {
        Some("")
    } else {
        path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\"))
    };
    let home = std::env::var("USERPROFILE")
        .ok()
        .or_else(|| std::env::var("HOME").ok());
    match (rest, home) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(path),
    }
}

/// Explicit path → PATH, typed [`AgentErrorKind::Discovery`] failures.
pub fn resolve_executable(
    executable_path: Option<&str>,
    command_name: &str,
) -> Result<ResolvedExecutable, AgentError> {
    if let Some(configured) = executable_path.filter(|p| !p.is_empty()) {
        let candidate = expanduser(configured);
        if !candidate.is_file() {
            let name = candidate
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Err(AgentError::new(
                AgentErrorKind::Discovery,
                format!(
                    "runner executable '{name}' was not found at its configured location — install it or fix 'executable_path' in ratchet.yaml"
                ),
            ));
        }
        return Ok(ResolvedExecutable {
            command: candidate.to_string_lossy().into_owned(),
            source: "explicit_path",
        });
    }
    if let Some(found) = which(command_name) {
        return Ok(ResolvedExecutable {
            command: found.to_string_lossy().into_owned(),
            source: "PATH",
        });
    }
    Err(AgentError::new(
        AgentErrorKind::Discovery,
        format!(
            "'{command_name}' was not found on PATH or configured locations — install it and re-run, or set 'executable_path' in ratchet.yaml"
        ),
    ))
}

/// Python `shutil.which` (3.12+): on Windows the current directory is
/// searched first and PATHEXT extensions are tried.
pub fn which(command: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
    if cfg!(windows) && std::env::var_os("NoDefaultCurrentDirectoryInExePath").is_none() {
        dirs.insert(0, PathBuf::from("."));
    }
    search_path(command, dirs)
}

/// Background discovery never searches a workspace or relative PATH entries.
pub fn which_on_absolute_path(command: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    search_path(
        command,
        std::env::split_paths(&path_var).filter(|dir| dir.is_absolute()),
    )
}

fn search_path(command: &str, dirs: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    if cfg!(windows) {
        let pathext = std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WS;.MSC".to_owned());
        let exts: Vec<String> = pathext
            .split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_owned)
            .collect();
        let lower = command.to_lowercase();
        let mut names = Vec::new();
        if exts.iter().any(|e| lower.ends_with(&e.to_lowercase())) {
            names.push(command.to_owned());
        }
        names.extend(exts.iter().map(|e| format!("{command}{e}")));
        for dir in dirs {
            for name in &names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    } else {
        dirs.into_iter()
            .map(|d| d.join(command))
            .find(|c| is_executable(c))
    }
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// `(clean_first_line, raw_output)` of `<command> --version`, both redacted;
/// any failure is `(None, None)` — an unknown version never blocks a run.
pub async fn probe_version(command: &str) -> (Option<String>, Option<String>) {
    let spec = LaunchSpec {
        argv: vec![command.to_owned(), "--version".to_owned()],
        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        env: parent_env(),
        timeout: VERSION_PROBE_TIMEOUT,
        output_limit: DEFAULT_STREAM_LIMIT.max(VERSION_RAW_CAP_CHARS),
        stdin_data: None,
    };
    let Ok(outcome) = execute(&spec).await else {
        return (None, None);
    };
    let parts: Vec<&str> = [outcome.stdout.text.trim(), outcome.stderr.text.trim()]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return (None, None);
    }
    let combined = parts.join("\n");
    let first = py::splitlines(&combined)
        .into_iter()
        .next()
        .unwrap_or_default();
    let raw = py::prefix(&first, VERSION_RAW_CAP_CHARS);
    (
        Some(py::prefix(&redact(&raw), 200)),
        Some(redact(&combined)),
    )
}

/// First whitespace token containing a digit, else the first token.
pub fn describe_version(raw: Option<&str>) -> Option<String> {
    let raw = raw?;
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    tokens
        .iter()
        .find(|t| t.chars().any(|c| c.is_numeric()))
        .or_else(|| tokens.first())
        .map(|t| (*t).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_version_picks_the_numeric_token() {
        assert_eq!(
            describe_version(Some("fake-runner 1.2.3")),
            Some("1.2.3".to_owned())
        );
        assert_eq!(
            describe_version(Some("codex-cli")),
            Some("codex-cli".to_owned())
        );
        assert_eq!(describe_version(None), None);
    }
}
