//! Harness execution family (SPEC §27 P2, App. C): subscription-backed CLI
//! agents run as child processes under Relay's containment guarantees.
//!
//! * [`process`] — spawn with bounded capture, deadline ladder, and the
//!   process-tree guarantee (Windows Job Object / POSIX process group);
//! * [`discovery`] — executable resolution and version probing;
//! * [`env_policy`] — the allow-listed child environment (App. C.4);
//! * [`sanitization`] — redaction of anything persisted or rendered;
//! * [`runtime`] — the one `run()` pipeline every adapter shares;
//! * [`adapters`] — product-specific profiles (App. C.1: product names
//!   live only there).

pub mod adapters;
pub mod discovery;
pub mod env_policy;
pub mod mcp;
pub mod process;
pub mod py;
pub mod runtime;
pub mod sanitization;

pub use runtime::{HarnessAgent, HarnessProfile};
