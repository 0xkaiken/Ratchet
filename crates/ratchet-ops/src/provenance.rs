//! `ratchet why` (reference `ratchet/cli/main.py::why`, SPEC §27 P8): explain
//! one canonical decision from a read-only ledger.

use std::path::Path;

use ratchet_config::{ConfigError, WorkspaceLayout};
use ratchet_domain::json::Json;
use ratchet_engine::decision_provenance::{ProvenanceError, build_decision_provenance};
use ratchet_store::{SCHEMA_VERSION, Store, rows};

use crate::OpsError;

impl From<ProvenanceError> for OpsError {
    fn from(err: ProvenanceError) -> Self {
        match err {
            ProvenanceError::Contradiction(message) => OpsError::Refused(message),
            ProvenanceError::Store(err) => OpsError::Store(err),
        }
    }
}

/// The `ratchet.decision.provenance.v1` document of the decision `selector`
/// names by id or unique id prefix. The ledger is opened read-only and must
/// already be at the current schema.
pub fn why(root: &Path, selector: &str) -> Result<Json, OpsError> {
    let layout = WorkspaceLayout::new(root);
    if !layout.db_path.exists() {
        return Err(ConfigError(format!(
            "workspace not initialized - run 'ratchet init' in {} first",
            root.display()
        ))
        .into());
    }
    let store = Store::open_read_only(&layout.db_path)?;
    let current = store.schema_version()?;
    if current != SCHEMA_VERSION {
        return Err(ConfigError(format!(
            "ledger schema v{current} requires v{SCHEMA_VERSION}; migrate with a normal Ratchet command"
        ))
        .into());
    }
    let conn = store.conn();
    let matches = match rows::load_decision(conn, selector)? {
        Some(exact) => vec![exact],
        None => rows::decisions_with_prefix(conn, selector)?,
    };
    let [decision] = matches.as_slice() else {
        return Err(OpsError::Refused(
            "decision ID is unknown or ambiguous".to_owned(),
        ));
    };
    Ok(build_decision_provenance(conn, decision)?)
}
