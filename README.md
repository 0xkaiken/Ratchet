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

## Install

Download from the
[latest release](https://github.com/utkuvibing/relay-rewrite/releases/latest):

- **Relay Desktop**: `Relay-Setup-<version>-<arch>.exe` (Windows x64 or arm64;
  `Relay-Setup-<version>.exe` installs either),
  `Relay-<version>-universal.dmg` (macOS), `Relay-<version>-<arch>.AppImage`
  or `relay-desktop_<version>_<arch>.deb` (Linux). The `relay` CLI is inside
  the app (`resources/bin`).
- **CLI only**: `relay-v<version>-<target>.zip` (Windows) or `.tar.gz`
  (macOS, Linux). Unpack it and put `relay` on your `PATH`. Every file is
  listed in the release's `SHA256SUMS`:

```bash
sha256sum --check --ignore-missing SHA256SUMS
```

## Quick start

```bash
cd my-project
relay init                     # writes relay.yaml and .relay/, opens the ledger
relay status                   # agents, auth, tasks
export OPENAI_API_KEY=...      # keys come from the environment, never relay.yaml
relay ask gpt "What does this repository do?"
```

Coding agents (Claude Code, Codex, Antigravity) are added to `relay.yaml`
as harness agents and keep their own login:

```yaml
agents:
  claude: {backend: harness, adapter: claude_code}
roles:
  planner: claude
  implementer: claude
```

```bash
relay build "Add a --json flag to the export command"
relay inspect <task_id>                     # transitions, evidence, review findings
relay approve <task_id> --by human:<you>    # the human approval that closes it
relay room create design                    # a persistent Room with a seat per bound role
relay room ask --by human:<you> @planner "How should we split this?"  # see `relay room --help`
```

Relay Desktop does the same from a window: open a folder, add agents on
the Agents screen, then start a build, an ask, a Room or a discussion.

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
`.deb`) with the release `relay` binary inside.

R9 (release) is built and waits on the owner: `release.yml` turns a
`vX.Y.Z` tag on `main` into a draft GitHub release (CLI archives for six
targets, installers for Windows/macOS/Linux on x64 and arm64, checksums,
the CHANGELOG section as notes) after the full CI, and refuses unsigned
builds. See [`docs/RELEASING.md`](docs/RELEASING.md).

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
| R9 🚧 | Cut-over, first signed release: pipeline, version and docs done; signing accounts and the first tag are the owner's |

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

Releases: [`docs/RELEASING.md`](docs/RELEASING.md) (`cargo xtask
release-check`, `dist-cli`, `smoke-cli` run every release step locally).

## Documents

- [`docs/plans/native-rewrite-plan.md`](docs/plans/native-rewrite-plan.md):
  architecture, technology choices, oracle strategy, slices, distribution.
- [`docs/SPEC.md`](docs/SPEC.md): the product specification. Appendix E
  covers the native runtime and desktop distribution.
- [`AGENTS.md`](AGENTS.md): working rules for coding agents in this repo.
- [`CHANGELOG.md`](CHANGELOG.md): what each release changed.
- [`docs/RELEASING.md`](docs/RELEASING.md): how a release is cut.

## License

[MIT](LICENSE)
