# Ratchet

This repo holds **Ratchet** (originally ported from Relay's Python
implementation at `utkuvibing/relay`): a Rust core/CLI/server (`ratchet-*`
crates, `ratchet` CLI) plus an Electron + React desktop app (`apps/desktop`).

- Before choosing a crate, module location, dependency, IPC shape or slice
  scope, read `docs/plans/native-rewrite-plan.md`.
- For domain semantics (state machine, evidence, approvals, rooms, protocols,
  permissions), `docs/SPEC.md` is authoritative. Native runtime and desktop
  rules are in Appendix E.
- The historical Python reference repository pinned in `reference.toml` is
  read-only for this project: open no branches or PRs there.

## Verification

A change is done when:

1. `cargo xtask oracle --target rust` is green (E2E tests in `e2e/tests/`,
   with `ratchet_e2e::RUST_COMPLETED` covering the implemented slices).
2. `cargo xtask arch`, `cargo xtask ts-types --check`,
   `cargo xtask release-check`, and
   `cargo clippy --workspace --all-targets -- -D warnings` pass.
3. For desktop changes: `npm run typecheck`, `npm run lint`, `npm test`, and
   `npm run e2e` pass in `apps/desktop`.

## Testing rules

- Write the test first, then the code.
- E2E oracle tests are the default testing mechanism. Each one leaves a
  verifiable, repeatable artifact under `e2e/out/`.
- Test a unit in isolation only for an invariant E2E can't observe. Before
  writing it, list every way it could fail.
