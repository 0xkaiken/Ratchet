//! Cross-implementation ledger compatibility (SPEC App. E.5): a ledger
//! written by one implementation is fully usable by the other.
//!
//! These run on the Rust target only (they need both binaries) and assert
//! directly instead of writing a parity artifact.

use relay_e2e::fake_openai::{FakeOpenAi, FakeResponse};
use relay_e2e::{Oracle, Slice, Step};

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

/// Runs one `relay` command with one implementation.
type Invoke = fn(&mut Oracle, &[&str]) -> Step;

fn debate_config(base_url: &str, turns: Option<u32>) -> String {
    let mut text = String::from("agents:\n");
    for name in ["arch", "crit", "repo", "mod"] {
        text.push_str(&format!(
            "  {name}:\n    backend: api\n    adapter: openai_compatible\n    model: oracle-model\n    base_url: {base_url}\n"
        ));
    }
    text.push_str(
        "roles:\n  architect: arch\n  critic: crit\n  repository_expert: repo\n  moderator: mod\n",
    );
    if let Some(turns) = turns {
        text.push_str(&format!(
            "communication:\n  budgets:\n    max_agent_turns: {turns}\n    max_blocking_messages: 3\n"
        ));
    }
    text
}

/// One implementation starts a debate that stops at the default 16-turn
/// allowance; the other resumes it after an explicit increase. Pinned
/// definitions, participant fingerprints, request identities and outcome
/// observations must mean the same thing to both.
fn discussion_handoff(name: &str, reference_starts: bool) {
    let Some(mut o) = Oracle::cross(name, Slice::R5) else {
        return;
    };
    let responses = (1..=22)
        .map(|i| FakeResponse::completion(&format!("turn {i}"), 10, 5))
        .collect();
    let server = FakeOpenAi::start(responses);
    o.set_env("OPENAI_API_KEY", "sk-oracle-test-key");
    o.write("relay.yaml", &debate_config(&server.base_url(), None));
    let (start, finish): (Invoke, Invoke) = if reference_starts {
        (|o, a| o.reference(a), |o, a| o.relay(a))
    } else {
        (|o, a| o.relay(a), |o, a| o.reference(a))
    };
    assert_eq!(start(&mut o, &["init"]).exit_code, 0);
    let first = start(&mut o, &["discuss", "Cross-implementation debate"]);
    assert_eq!(first.exit_code, 1, "{first:?}");
    assert!(first.stdout.contains("budget_exhausted"), "{first:?}");
    let execution = o.ledger().rows("protocol_executions").remove(0);
    let id = execution["id"].as_str().expect("id").to_owned();

    o.write("relay.yaml", &debate_config(&server.base_url(), Some(22)));
    let resumed = finish(&mut o, &["discuss", "--resume", &id]);
    assert_eq!(resumed.exit_code, 0, "{resumed:?}");
    assert!(
        resumed.stdout.contains("Last outcome: complete"),
        "{resumed:?}"
    );
    let inspected = start(&mut o, &["inspect-discussion", &id]);
    assert_eq!(inspected.exit_code, 0, "{inspected:?}");
    assert!(
        inspected.stdout.contains("complete (8/8 stages)"),
        "{inspected:?}"
    );
    assert!(!inspected.stdout.contains("stale"), "{inspected:?}");

    assert_eq!(server.finish().as_array().map(Vec::len), Some(22));
    let ledger = o.ledger();
    assert_eq!(
        ledger.count("runs"),
        22,
        "no delivery repeats across implementations"
    );
    assert_eq!(ledger.count("messages"), 44);
}

#[test]
fn cross_rust_resumes_reference_discussion() {
    discussion_handoff("cross_rust_resumes_reference_discussion", true);
}

#[test]
fn cross_reference_resumes_rust_discussion() {
    discussion_handoff("cross_reference_resumes_rust_discussion", false);
}
