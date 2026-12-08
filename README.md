# Ratchet

Ratchet is a local-first orchestration runtime for AI models, coding agents and
the tools around them. It gives agents shared, durable state and coordinates
bounded handoffs between them.

This repository holds the native build of Ratchet:

- **`ratchet` CLI:** one dependency-free executable (Rust) for Windows, macOS
  and Linux.
- **Ratchet Desktop:** an installable desktop app (Electron + React) that runs
  the same `ratchet` binary as a local sidecar.

Ratchet began as a native rewrite of the earlier Python implementation at
[`utkuvibing/relay`](https://github.com/utkuvibing/relay) (pinned for
historical reference in [`reference.toml`](reference.toml)).

## Install

Download from the
[latest release](https://github.com/0xkaiken/Ratchet/releases/latest):

- **Ratchet Desktop**: `Ratchet-Setup-<version>-<arch>.exe` (Windows x64 or arm64;
  `Ratchet-Setup-<version>.exe` installs either),
  `Ratchet-<version>-universal.dmg` (macOS), `Ratchet-<version>-<arch>.AppImage`
  or `ratchet-desktop_<version>_<arch>.deb` (Linux). The `ratchet` CLI is inside
  the app (`resources/bin`).
- **CLI only**: `ratchet-v<version>-<target>.zip` (Windows) or `.tar.gz`
  (macOS, Linux). Unpack it and put `ratchet` on your `PATH`. Every file is
  listed in the release's `SHA256SUMS`:

```bash
sha256sum --check --ignore-missing SHA256SUMS
```

## Quick start

```bash
cd my-project
ratchet init                   # writes ratchet.yaml and .ratchet/, opens the ledger
ratchet status                 # agents, auth, tasks
export OPENAI_API_KEY=...      # keys come from the environment, never ratchet.yaml
ratchet ask gpt "What does this repository do?"
```

Coding agents (Claude Code, Codex, Antigravity) are added to `ratchet.yaml`
as runner agents and keep their own login (`backend: harness` / `harness:` is
also accepted as a backward-compatibility alias):

```yaml
agents:
  claude: {backend: runner, adapter: claude_code}
roles:
  planner: claude
  implementer: claude
```

```bash
ratchet build "Add a --json flag to the export command"
ratchet inspect <task_id>                     # transitions, evidence, review findings
ratchet approve <task_id> --by human:<you>    # the human approval that closes it
ratchet room create design                    # a persistent Room with a seat per bound role
ratchet room ask --by human:<you> @planner "How should we split this?"  # see `ratchet room --help`
```

Ratchet Desktop does the same from a window: open a folder, add agents on
the Agents screen, then start a build, an ask, a Room or a discussion.

## Status

The native `ratchet` binary runs the full P0–P9 surface — `init`, `status`,
`ask`, `build`, `continue`, `approve`, `task-create`, `message-send`,
`history`, `inspect`, `discuss`, `inspect-discussion`, `why`, `serve` and
every `ratchet room` command. Builds route stage signals through the
conversation bus, and bounded discussions run a declarative protocol (the
bundled three-round debate or a custom YAML) in a dedicated Room, stop at
their budgets with a durable escalation, and resume from the ledger.
Persistent Rooms hold stable role seats and a canonical feed. Their seats
answer targeted asks with a reconstructed participant context and an honest
session-resume fallback, and promote consequential decisions. A human freeze
of a planner's Room plan binds a Room task that builds like any other, and
`room graph` shows the canonical plan, decision and finding graph.
`ratchet why` explains any decision from the ledger alone, naming every link
an older ledger lacks. `ratchet serve` exposes the workspace as the
authenticated loopback `/v1` API with a replayable event WebSocket, and with
`RATCHET_SERVER_URL` set the CLI sends `status`, `task-create`,
`message-send`, `approve`, `room graph` and `discuss` to a running server.
`ratchet serve --sidecar` (token on stdin, one JSON ready line, exit and
runner tree-kill on stdin EOF) is the process the Electron desktop app drives,
and the server carries the rest of the operations (history, inspect, why,
discussions, every Room command, and `202` background operations for `ask`,
`build`, `continue`, `discuss`, Room asks and decisions). The Electron shell
runs one sidecar per open workspace behind a validated `window.ratchet`
bridge, enforces the security baseline, and cleans up every sidecar when the
app exits. Its screens cover the CLI: Rooms (feed, seats, ask, decide,
freeze, close, graph), discussions, the build timeline with Continue and a
deliberate Approve, runs, `why`, agents and settings. `npm run dist` builds
the installers (NSIS + portable on Windows, a universal `.dmg`, AppImage +
`.deb`) with the release `ratchet` binary inside.

R9 (release) is built and waits on the owner: `release.yml` turns a
`vX.Y.Z` tag on `main` into a draft GitHub release (CLI archives for six
targets, installers for Windows/macOS/Linux on x64 and arm64, checksums,
the CHANGELOG section as notes) after the full CI, and refuses unsigned
builds. See [`docs/RELEASING.md`](docs/RELEASING.md).

| Slice | Scope |
| --- | --- |
| R0 ✅ | Workspace, CI, oracle suite skeleton |
| R1 ✅ | Ledger schema v9, config, discovery; `init`, `status` |
| R2 ✅ | Runner runtime, API adapter; `ask` |
| R3 ✅ | Build engine: lifecycle, verification, review contract, fix loop; `build`, `continue`, `approve` |
| R4 ✅ | Conversation bus, delivery, policy, in-build stage signals; `task-create`, `message-send`, `history`, `inspect` |
| R5 ✅ | Protocol definitions and runner, stage policy, discussion view; `discuss`, `inspect-discussion` |
| R6 ✅ | Rooms: lifecycle, seats, feed, participant context, decisions, freeze, Room-bound builds, graph; `ratchet room *`, `message-send --room` |
| R7 ✅ | Decision provenance, `ratchet why`; `ratchet serve` REST + event WebSocket; CLI server mode |
| R8 ✅ | Sidecar mode, endpoint additions, Ratchet Desktop (Electron + React): shell, screens, installers (signing pending accounts) |
| R9 🚧 | Cut-over, first signed release: pipeline, version and docs done; signing accounts and the first tag are the owner's |

## Development

Requires the Rust toolchain from `rust-toolchain.toml` (rustup installs it).

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo xtask arch                          # crate dependency directions
cargo xtask oracle --target rust          # black-box E2E suite vs. the native build
cargo xtask ts-types                      # regenerate the desktop app's TypeScript DTO types
```

Ratchet Desktop (`apps/desktop`, Electron + React) needs Node 24 and a
`cargo build -p ratchet-cli -p ratchet-e2e --bins` (the app drives `target/debug/ratchet` as its
sidecar unless `RATCHET_BIN` points elsewhere; the E2E suite also uses the
fake runner):

```bash
cd apps/desktop
npm ci
npm run dev        # the app with hot reload
npm run typecheck && npm run lint && npm test
npm run e2e        # Playwright-for-Electron against the real sidecar
npm run dist       # installers in dist/ (needs `cargo build --release -p ratchet-cli`)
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
