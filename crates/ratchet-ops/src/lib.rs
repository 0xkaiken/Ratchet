//! The operations facade: one typed operation per user action. Every
//! transport (CLI, server, desktop sidecar, MCP, TUI) goes through it.
//! Wires the concrete adapter registry into the engine.

pub mod agents;
mod ask;
mod discuss;
mod mcp;
mod messages;
mod models;
pub mod native;
pub mod operations;
mod provenance;
mod room_exchange;
mod rooms;
mod runs;
mod tasks;
mod workspace;

pub use agents::{DetectedRunner, detect_installed_runners};
pub use ask::ask;
pub use discuss::{DiscussOutcome, discuss, inspect_discussion};
pub use messages::{HumanMessage, create_task, send_message};
pub use provenance::why;
pub use ratchet_engine::discussion::DiscussionView;
pub use ratchet_engine::room_feed::FeedEntry;
pub use ratchet_engine::room_freeze::RoomFreezeOutcome;
pub use ratchet_engine::room_graph::RoomGraph;
/// Desktop sidecar shutdown: kill every running runner tree (plan §5).
pub use ratchet_runner::process::shut_down as shut_down_runners;
/// The ledger schema this build reads and writes.
pub use ratchet_store::SCHEMA_VERSION;
pub use room_exchange::{RoomExchange, room_ask, room_decide};
pub use rooms::{
    FreezeArgs, RoomState, bind_room, close_room, create_room, freeze_room, graph_room, list_rooms,
    read_room, resume_room,
};
pub use runs::{RunDetail, history, run_detail};
pub use tasks::{TaskLedger, approve, build, continue_build, inspect, list_tasks};
pub use workspace::{init, status, status_discussions};

use ratchet_config::ConfigError;
use ratchet_store::StoreError;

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
    /// A safe, expected refusal at the operations boundary with its stable
    /// code (reference `OperationError`): `not_found`, `invalid_input` or
    /// `state_refused`.
    #[error("{message}")]
    Operation { code: &'static str, message: String },
    /// A Room selector that names no Room (reference `RoomLookupError`).
    #[error("{0}")]
    RoomLookup(String),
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

impl OpsError {
    /// A failure the reference reports as a bare `ValueError` or
    /// `IntegrityError`: a constraint violation or a ledger row that does
    /// not validate.
    pub fn is_integrity(&self) -> bool {
        match self {
            OpsError::Store(StoreError::InvalidRow(_)) => true,
            OpsError::Store(StoreError::Sqlite(rusqlite::Error::SqliteFailure(err, _))) => {
                err.code == rusqlite::ErrorCode::ConstraintViolation
            }
            _ => false,
        }
    }

    pub(crate) fn operation(code: &'static str, message: impl Into<String>) -> OpsError {
        OpsError::Operation {
            code,
            message: message.into(),
        }
    }
}

impl Env for ProcessEnv {
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}
