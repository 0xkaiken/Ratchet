//! Cross-implementation ledger compatibility (SPEC App. E.5): a ledger
//! written by one implementation is fully usable by the other.
//!
//! These run on the Rust target only (they need both binaries) and assert
//! directly instead of writing a parity artifact.

use relay_e2e::{Oracle, Slice};

#[test]
fn cross_rust_uses_reference_ledger() {
    let Some(mut o) = Oracle::cross("cross_rust_uses_reference_ledger", Slice::R1) else {
        return;
    };
    assert_eq!(o.reference(&["init"]).exit_code, 0);
    let before = o.ledger().dump();

    let status = o.relay(&["status"]);
    assert_eq!(status.exit_code, 0, "{status:?}");
    assert_eq!(
        o.ledger().dump(),
        before,
        "status must not change a current ledger"
    );

    let init = o.relay(&["init"]);
    assert_eq!(init.exit_code, 0, "{init:?}");
    assert_eq!(
        o.ledger().dump(),
        before,
        "re-init on a reference ledger must reuse the workspace row untouched"
    );
}

#[test]
fn cross_reference_uses_rust_ledger() {
    let Some(mut o) = Oracle::cross("cross_reference_uses_rust_ledger", Slice::R1) else {
        return;
    };
    assert_eq!(o.relay(&["init"]).exit_code, 0);
    let before = o.ledger().dump();

    let status = o.reference(&["status"]);
    assert_eq!(status.exit_code, 0, "{status:?}");
    assert!(status.stdout.contains("Relay status"), "{status:?}");

    let init = o.reference(&["init"]);
    assert_eq!(init.exit_code, 0, "{init:?}");
    assert_eq!(
        o.ledger().dump(),
        before,
        "the reference must accept the Rust ledger as current and reuse its workspace row"
    );
}
