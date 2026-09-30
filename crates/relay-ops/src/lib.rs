//! The operations facade: one typed operation per user action. Every
//! transport (CLI, server, desktop sidecar, MCP, TUI) goes through it.
//! Wires the concrete adapter registry into the engine.

pub mod agents;
mod ask;
mod tasks;
mod workspace;

pub use ask::ask;
pub use tasks::{approve, build, continue_build};
pub use workspace::{init, status};

use relay_config::ConfigError;
use relay_store::StoreError;

#[derive(Debug, thiserror::Error)]
pub enum OpsError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("{0}")]
    Io(String),
    /// A typed pre-execution refusal (build/continue); nothing persisted.
    #[error("{0}")]
    Refused(String),
    /// No adapter is registered under the configured name.
    #[error("{0}")]
    UnknownAdapter(String),
    /// Behavior whose slice has not been ported yet; never guessed at.
    #[error("{what} is not ported to the native build yet (slice {slice})")]
    Unported {
        what: &'static str,
        slice: &'static str,
    },
}

/// Read-only view of the process environment (injectable for tests).
pub trait Env {
    fn var(&self, name: &str) -> Option<String>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessEnv;

impl Env for ProcessEnv {
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}
