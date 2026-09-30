# relay-rewrite

This repo is a **port**: Relay's Python implementation (`utkuvibing/relay`,
the **reference**) rewritten as a Rust core/CLI/server plus an Electron +
React desktop app. The reference's observable behavior is the contract. The
port matches it exactly, and new behavior waits until the parity gate.

- Before choosing a crate, module location, dependency, IPC shape or slice
  scope, read `docs/plans/native-rewrite-plan.md`.
- For domain semantics (state machine, evidence, approvals, rooms, protocols,
  permissions), `docs/SPEC.md` is authoritative. The rewrite's own rules are
  in Appendix E.
- When the plan and SPEC don't settle a behavior question, the reference
  source at the commit pinned in `reference.toml` does. Read it there, not
  from memory.

## Porting a slice

1. Write the slice's oracle tests in `e2e/tests/`, declared with the
   slice they belong to, and get them green with
   `cargo xtask oracle --target reference`.
2. Port the behavior into the owning crate, then bump
   `relay_e2e::RUST_COMPLETED` to the slice.
3. Done when `cargo xtask oracle --target rust` is green, `cargo xtask parity`
   reports no differences, and `cargo xtask arch` and
   `cargo clippy --workspace --all-targets -- -D warnings` pass.

A reference bug found while porting: write an oracle test that pins the
correct behavior, fix it in `utkuvibing/relay`, then bump `reference.toml`
in the same PR as the Rust fix.

## Testing rules

- Write the test first, then the code.
- E2E oracle tests are the default testing mechanism. Each one leaves a
  verifiable, repeatable artifact under `e2e/out/`.
- Test a unit in isolation only for an invariant E2E can't observe. Before
  writing it, list every way it could fail.
