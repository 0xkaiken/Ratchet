# Ratchet

Running coding agents across separate terminal tabs works until one contradicts what another decided an hour ago, or declares a patch finished when tests never ran.

Ratchet keeps models out of workflow state. It is a local-first orchestration runtime for coding agents that holds every task, message, and decision in one SQLite ledger inside your repository. Ratchet does not call raw LLM APIs or run its own model tool loop. It orchestrates the coding agents already on your machine, such as Claude Code, Codex, and Antigravity, while each keeps its own OAuth or CLI login. Agents write opinions, plans, reviews, and diffs. Ratchet runs the state machine, enforces turn budgets, checks your test command, and leaves every task open until a named human signs off.

This repository builds both products from one Rust core:

- **`ratchet` CLI and TUI.** One Rust binary with bundled SQLite for Windows, macOS, and Linux. Running `ratchet` in a terminal opens the interactive TUI; passing a subcommand runs scriptable CLI mode. No Python install or external database required.
- **Ratchet Desktop.** An Electron and React app that spawns the same `ratchet` binary as a local sidecar per workspace.

![Ratchet Desktop walkthrough of workspace overview, live Room exchange, decision provenance, and deliberate build approval](docs/assets/demo.gif)

## How work moves through Ratchet

Every initialized repository holds a `ratchet.yaml` config file and a `.ratchet/ratchet.sqlite3` ledger. Four workflows operate on that ledger in both the CLI and Ratchet Desktop.

### Persistent Rooms

A Room is a workspace channel with fixed role seats such as `@planner`, `@architect`, `@implementer`, and `@reviewer`. Each seat binds to a local coding agent and answers questions from context rebuilt out of canonical Room records. If a runner rejects session resume, Ratchet falls back once to a fresh run and logs the fallback in the ledger.

Room seats run read-only. Inside a Room, an agent cannot edit files, run mutating shell commands, or invoke write MCP servers. When a thread settles on a choice, `@planner` records a structured decision that cites earlier messages. When a plan is ready, a human freezes that planner reply into a Room-bound task that enters implementation without re-running planning.

![Ratchet Desktop Room screen with seated agents on the right rail and a Markdown answer with a Rust snippet](docs/assets/room.png)

### Builds with verification and human sign-off

`ratchet build` refuses to start on a dirty git working tree so every recorded diff belongs only to that build. From there, a task walks nine states in order: `created`, `context_ready`, `plan_ready`, `implementing`, `implemented`, `verifying`, `reviewing`, `approval_required`, and `done`.

After the implementer edits code, Ratchet runs your configured verification command, stores the diff and exit status as ledger evidence, and hands the result to a reviewer that must reply in Ratchet's structured review JSON. Failed checks or review findings enter a bounded fix loop. Even after tests and review pass, the build parks at `approval_required`. Nothing closes a task except a human signing off by name.

![Ratchet Desktop task detail with the nine-state rail parked at Approval and the ledger timeline](docs/assets/task-approval.png)

### Bounded discussions

`ratchet discuss` runs a declarative YAML protocol inside a dedicated Room. The bundled `debate` protocol seats `architect`, `critic`, `repository_expert`, and `moderator` through independent analysis, three rounds of critique and rebuttal, and a final synthesis.

Budgets are hard caps. When a discussion hits `max_agent_turns` or `max_blocking_messages`, Ratchet stops and writes a durable escalation with the exact reason. It never raises limits behind your back. Inspect the partial outputs, raise the cap in `ratchet.yaml` if the thread needs more rounds, and resume from the ledger. Finishing a debate writes a synthesis, not a build approval.

![Ratchet Desktop discussion screen with all eight stages of the debate protocol and each seat status](docs/assets/discussion.png)

### Decision provenance with `why`

Three weeks after a debate or a Room decision, nobody remembers which message convinced the planner. `ratchet why <decision_id>` opens `.ratchet/ratchet.sqlite3` read-only and rebuilds the chain from the ledger alone: the accepted statement, the rationale, the exact request and reply, cited messages, backing runs, and any decision it replaced. If an older ledger lacks a link, `why` prints the missing link instead of guessing.

| Workspace overview | Decision provenance |
| --- | --- |
| ![Ratchet Desktop workspace overview with approval banner, active task rail, quick-start matrix, and recent tasks](docs/assets/overview.png) | ![Ratchet Desktop Why screen with the accepted decision, reply JSON, original request, and cited proposal](docs/assets/why.png) |

## Quick start

Initialize a repository and add the coding agents installed on your machine:

```bash
cd my-project
ratchet                        # opens the interactive TUI in a terminal; press i to initialize
ratchet init                   # writes ratchet.yaml, .ratchet/profile.yaml, and the SQLite ledger
ratchet status                 # configured runners, recent tasks, active Room
```

Ratchet does not take raw API keys or call model APIs directly. Coding agents keep their own OAuth or CLI logins and run as managed child processes. Add Claude Code, Codex, or Antigravity to `ratchet.yaml` with `backend: runner`, bind roles, and point `verification` at your test command:

```yaml
agents:
  claude:
    backend: runner
    adapter: claude_code
  codex:
    backend: runner
    adapter: codex_cli
    runner:
      grant: workspace_write
  agy:
    backend: runner
    adapter: antigravity_cli

roles:
  planner: claude
  implementer: codex
  reviewer: agy

verification:
  program: cargo
  args: ["test"]
  timeout_seconds: 120
```

Legacy configs that still use `backend: harness` or a `harness:` block continue to parse as aliases for `runner`.

Once agents and roles are wired up, run one-off questions, builds, Rooms, debates, and provenance queries from the same workspace:

```bash
ratchet ask claude "What does this repository do?"
ratchet build "Add a --json flag to the export command"
ratchet inspect <task_id>
ratchet approve <task_id> --by alex

ratchet room create "Rate-limit redesign"
ratchet room ask @planner "Fixed window or sliding window per API key?" --by alex
ratchet room decide @planner "Adopt a 60s Redis sliding window?" --by alex
ratchet room graph "Rate-limit redesign"
ratchet why <decision_id>

ratchet discuss "Should session tokens move from Postgres to Redis?"
```

Ratchet Desktop runs the same operations from a window. Open a folder, add or bind agents on the Agents screen, choose per-seat models or per-agent MCP servers, and launch a build, ask, Room, or discussion without hand-editing YAML. The Agents screen edits `ratchet.yaml` in place without stripping your comments. If validation fails, it rolls the file back.

## Architecture choices

Ratchet started as a Python prototype at [`utkuvibing/relay`](https://github.com/utkuvibing/relay), pinned in [`reference.toml`](reference.toml) as a read-only behavior reference. Distributing Python with eight runtime dependencies made every `ratchet status` call wait on imports and ruled out clean signed desktop installers. Rewriting the core in Rust fixed both. Ledger schema v9 did not change, so existing ledgers open in either build.

Three deliberate trade-offs shape the native build:

- **One sidecar binary, no native Node addon.** Ratchet Desktop spawns `ratchet serve --sidecar`, sends a session token over stdin, and talks over authenticated loopback HTTP and WebSocket. A crashed coding agent cannot take the window down, and the CLI, headless server mode via `ratchet serve`, and Desktop all execute one code path. When stdin closes, the sidecar terminates its child runner process tree through a Windows Job Object or POSIX process group.
- **Sandboxed renderer.** The Electron renderer runs with `contextIsolation: true`, `sandbox: true`, no Node access, and one frozen `window.ratchet` IPC bridge that the main process validates. It never sees the sidecar token or socket. Agent Markdown renders raw HTML as plain text and blocks remote links and images.
- **Electron over Tauri.** Installers weigh roughly 90 to 120 MB, heavier than Tauri. We accepted that cost so Windows, macOS, and Linux all run one Chromium engine with no WebView2 or WebKitGTK drift.

## Install

Download builds from the [latest GitHub release](https://github.com/0xkaiken/Ratchet/releases/latest) once published:

- **Ratchet Desktop.** Windows x64 and arm64 NSIS installers named `Ratchet-Setup-<version>.exe` plus portable executables, a macOS universal `.dmg`, and Linux AppImage or `.deb` packages. The `ratchet` CLI sits inside the app under `resources/bin`.
- **CLI archive.** `ratchet-v<version>-<target>.zip` on Windows or `.tar.gz` on macOS and Linux. Unpack it and put `ratchet` on your `PATH`.

Verify downloads against the release `SHA256SUMS` file:

```bash
sha256sum --check --ignore-missing SHA256SUMS
```

Or install the `ratchet` CLI directly from a local checkout onto your `PATH`:

```bash
cargo install --path crates/ratchet-cli --locked
```

## Project status

Every runtime and desktop slice from R0 through R8 passes the black-box oracle E2E suite against the native Rust build. That covers the full CLI command set, build engine and review loop, conversation bus, declarative protocol runner, persistent Rooms, `why` provenance, loopback `/v1` API and WebSocket server, CLI server mode via `RATCHET_SERVER_URL`, sidecar lifecycle, and every Ratchet Desktop screen and installer target.

The release workflow in [`.github/workflows/release.yml`](.github/workflows/release.yml) builds six CLI targets and cross-platform desktop installers, runs full CI and packaged smoke tests, and refuses to publish unsigned artifacts. Cutting the first signed public release tag still waits on the repository owner's Windows and macOS signing accounts. See [`docs/RELEASING.md`](docs/RELEASING.md) for the release checklist.

## Development

Building the Rust workspace requires the toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml):

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo xtask arch                  # verify crate dependency directions
cargo xtask oracle --target rust  # black-box E2E oracle suite against the Rust binary
cargo xtask ts-types              # regenerate desktop TypeScript DTOs from ratchet-api
cargo xtask release-check         # verify version parity and CHANGELOG formatting
```

Running Ratchet Desktop locally requires Node 24 and debug builds of `ratchet` and `fake-runner`:

```bash
cargo build -p ratchet-cli -p ratchet-e2e --bins
cd apps/desktop
npm ci
npm run dev        # Electron app with hot reload against target/debug/ratchet
npm run typecheck
npm run lint
npm test
npm run e2e        # Playwright for Electron against the real sidecar
```

To package installers locally into `apps/desktop/dist/`, build the release CLI first:

```bash
cargo build --release -p ratchet-cli
cd apps/desktop
npm run dist
```

## Further reading

- [`docs/SPEC.md`](docs/SPEC.md) holds the product specification, state machine, evidence rules, Room semantics, and native desktop rules in Appendix E.
- [`docs/plans/native-rewrite-plan.md`](docs/plans/native-rewrite-plan.md) covers crate layout, dependency directions, oracle testing, and packaging decisions.
- [`docs/RELEASING.md`](docs/RELEASING.md) documents local and CI release steps.
- [`CHANGELOG.md`](CHANGELOG.md) lists release changes.
- [`AGENTS.md`](AGENTS.md) sets working and verification rules for coding agents in this repository.

## License

[MIT](LICENSE)
