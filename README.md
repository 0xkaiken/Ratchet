# Relay (native rewrite)

Relay is a local-first orchestration runtime for AI models, coding agents and
the tools around them. It gives agents shared, durable state and coordinates
bounded handoffs between them.

This repository is the **native rewrite** of Relay:

- **`relay` CLI:** one dependency-free executable (Rust) for Windows, macOS
  and Linux.
- **Relay Desktop:** an installable desktop app (Electron + React) that runs
  the same `relay` binary as a local sidecar.

The Python implementation at
[`utkuvibing/relay`](https://github.com/utkuvibing/relay) is the reference
implementation. It is feature-frozen and pinned by commit in
[`reference.toml`](reference.toml). The rewrite is complete when a black-box
oracle test suite passes identically against both implementations.

## Status

R7 done: the native `relay` binary runs the full P0–P9 surface — `init`,
`status`, `ask`, `build`, `continue`, `approve`, `task-create`,
`message-send`, `history`, `inspect`, `discuss`, `inspect-discussion`,
`why`, `serve` and every `relay room` command — with parity
against the reference (identical ledger, prompts, diffs, canonical records,
files and output), and ledgers move freely between the two implementations.
Builds route stage signals through the conversation bus, and bounded
discussions run a declarative protocol (the bundled three-round debate or a
custom YAML) in a dedicated Room, stop at their budgets with a durable
escalation, and resume from the ledger. Persistent Rooms hold stable role
seats and a canonical feed. Their seats answer targeted asks with a
reconstructed participant context and an honest session-resume fallback,
and promote consequential decisions. A human freeze of a planner's Room
plan binds a Room task that builds like any other, and `room graph` shows
the canonical plan, decision and finding graph. `relay why` explains any
decision from the ledger alone, naming every link an older ledger lacks.
`relay serve` exposes the workspace as the authenticated loopback `/v1` API
with a replayable event WebSocket, and with `RELAY_SERVER_URL` set the CLI
sends `status`, `task-create`, `message-send`, `approve`, `room graph` and
`discuss` to a running server. R8 is done locally: `relay serve --sidecar`
(token on stdin, one JSON ready line, exit and harness tree-kill on stdin
EOF) is the process the Electron desktop app drives, and the server
carries the rest of the operations (history, inspect, why, discussions,
every Room command, and `202` background operations for `ask`, `build`,
`continue`, `discuss`, Room asks and decisions). The Electron shell runs:
one sidecar per open workspace, a validated `window.relay` bridge, the
security baseline, and no orphaned sidecar when the app is killed. Its
screens cover the CLI: Rooms (feed, seats, ask, decide, freeze, close,
graph), discussions, the build timeline with Continue and a deliberate
Approve, runs, `why`, agents and settings. `npm run dist` builds the
installers (NSIS + portable on Windows, a universal `.dmg`, AppImage +
`.deb`) with the release `relay` binary inside; signed builds wait for
signing accounts, and the release pipeline is R9.

| Slice | Scope |
| --- | --- |
| R0 ✅ | Workspace, CI, oracle suite skeleton |
| R1 ✅ | Ledger schema v9, config, discovery; `init`, `status` |
| R2 ✅ | Harness runtime, API adapter; `ask` |
| R3 ✅ | Build engine: lifecycle, verification, review contract, fix loop; `build`, `continue`, `approve` |
| R4 ✅ | Conversation bus, delivery, policy, in-build stage signals; `task-create`, `message-send`, `history`, `inspect` |
| R5 ✅ | Protocol definitions and runner, stage policy, discussion view; `discuss`, `inspect-discussion` |
| R6 ✅ | Rooms: lifecycle, seats, feed, participant context, decisions, freeze, Room-bound builds, graph; `relay room *`, `message-send --room` |
| R7 ✅ | Decision provenance, `relay why`; `relay serve` REST + event WebSocket; CLI server mode |
| R8 ✅ | Sidecar mode, endpoint additions, Relay Desktop (Electron + React): shell, screens, installers (signing pending accounts) |
| R9 | Cut-over, first signed release |

## Development

Requires the Rust toolchain from `rust-toolchain.toml` (rustup installs it)
and [uv](https://docs.astral.sh/uv/) for the reference implementation.

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo xtask arch                          # crate dependency directions
cargo xtask oracle --target reference     # oracle suite vs. the pinned Python reference
cargo xtask oracle --target rust          # oracle suite vs. the native build
cargo xtask parity                        # the two artifact trees must match
cargo xtask gen-migrations                # regenerate store migrations from the reference
cargo xtask ts-types                      # regenerate the desktop app's TypeScript DTO types
```

Relay Desktop (`apps/desktop`, Electron + React) needs Node 24 and a
`cargo build -p relay-cli -p relay-e2e --bins` (the app drives `target/debug/relay` as its
sidecar unless `RELAY_BIN` points elsewhere; the E2E suite also uses the
fake harness):

```bash
cd apps/desktop
npm ci
npm run dev        # the app with hot reload
npm run typecheck && npm run lint && npm test
npm run e2e        # Playwright-for-Electron against the real sidecar
npm run dist       # installers in dist/ (needs `cargo build --release -p relay-cli`)
```

## Documents

- [`docs/plans/native-rewrite-plan.md`](docs/plans/native-rewrite-plan.md):
  architecture, technology choices, oracle strategy, slices, distribution.
- [`docs/SPEC.md`](docs/SPEC.md): the product specification. Appendix E
  covers the native runtime and desktop distribution.
- [`AGENTS.md`](AGENTS.md): working rules for coding agents in this repo.

## License

MIT
