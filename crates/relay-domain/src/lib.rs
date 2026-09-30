//! Domain records, enums, ids, the task state machine, evidence rules, stage
//! policy and protocol model. Pure: no I/O, no async runtime, no SQLite.
//! Also defines the transport-neutral `Agent` trait that adapters implement.
//!
//! Every string value here (enum values, id and timestamp formats) is part of
//! the ledger contract shared with the reference implementation
//! (SPEC App. E.5); change none of them without a schema migration.

pub mod agent;
pub mod build_records;
pub mod difflib;
pub mod dump;
pub mod ids;
pub mod json;
pub mod lifecycle;
pub mod policy;
pub mod protocol;
pub mod pyjson;
pub mod pytext;
pub mod records;
pub mod review;
pub mod signal;
pub mod timestamp;
pub mod vocab;
pub mod workspace;

pub use ids::new_id;
pub use timestamp::Timestamp;
pub use workspace::{Workspace, WorkspaceKind};
