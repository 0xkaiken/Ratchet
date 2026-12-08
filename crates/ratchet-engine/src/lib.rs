//! Orchestration: ask/build drivers, fix loop, continue, conversation bus,
//! delivery, protocol runner, rooms and decision provenance. Reaches agents
//! only through the `Agent` trait.

pub mod ask;
pub mod baseline;
pub mod build;
pub mod bus;
pub mod decision_provenance;
pub mod decision_references;
pub mod delivery;
pub mod discussion;
pub mod ledger;
pub mod protocol_runner;
pub mod room_context;
pub mod room_feed;
pub mod room_freeze;
pub mod room_graph;
pub mod room_records;
pub mod rooms;
pub mod signals;
pub mod stage;
pub mod stage_facts;

pub use ask::{AskOutcome, run_ask};

use ratchet_store::StoreError;

/// Why a build, continue or approve did not proceed.
#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    /// A typed refusal (reference `BuildRefusal`/`ContinueRefusal`); `code`
    /// is the stable machine reason when the reference defines one.
    #[error("{message}")]
    Refusal {
        code: Option<&'static str>,
        message: String,
    },
    /// Records or behavior owned by a later rewrite slice.
    #[error("{what} is not ported to the native build yet (slice {slice})")]
    Unported {
        what: &'static str,
        slice: &'static str,
    },
    #[error("{0}")]
    StateMachine(String),
    #[error("{0}")]
    Io(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}
