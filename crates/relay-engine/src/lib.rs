//! Orchestration: ask/build drivers, fix loop, continue, conversation bus,
//! delivery, protocol runner, rooms and decision provenance. Reaches agents
//! only through the `Agent` trait.

pub mod ask;

pub use ask::{AskOutcome, run_ask};
