# Native Rewrite — Rust Core, Rust CLI, Electron + React Desktop

Status: accepted direction; not started. Normative rules live in
`docs/SPEC.md` Appendix E. This document is the technical plan: target
architecture, technology choices, the behavior-freeze (oracle) strategy,
the slice order, distribution, and risks.

**Repositories.** The rewrite lives in its own repository,
`utkuvibing/relay-rewrite` (this one). The Python implementation stays in
`utkuvibing/relay` as the **reference implementation**, pinned by commit in
`reference.toml` (§8). The two codebases never share a working tree, so
no branch can mix Python and Rust changes. `docs/SPEC.md` and `docs/plans/`
were forked from the reference repo at the pinned commit; from now on this
repository owns the specification.

## 0. Why

Ratchet must ship to end users as **two products from one core**:

* `ratchet` — a CLI installed as a single native executable;
* **Ratchet Desktop** — an installable desktop app (`.exe`/MSI on Windows,
  `.dmg` on macOS, AppImage/deb on Linux).

The Python implementation blocks both:

* **Distribution:** users need Python ≥ 3.11, a virtualenv and eight runtime
  dependencies (FastAPI, uvicorn, pydantic, httpx, rich, typer, pyyaml,
  websockets). Freezing it (PyInstaller/Nuitka) gives large, slow-starting,
  antivirus-flagged binaries, and CI has to build a separate one per OS.
* **Startup latency:** every CLI call imports the full dependency graph;
  `ratchet status` feels slow for a command that reads one SQLite file.
* **Desktop:** there is no good way to embed Python in a signed,
  auto-updating desktop installer.

Ratchet's workload is I/O-bound (it waits on model APIs and runner
processes), so raw CPU speed is not the goal. The goals are: one
dependency-free binary, millisecond startup, and a core that both the CLI and
the desktop app use.

## 1. Decisions

| Area | Decision |
| --- | --- |
| Core + CLI + server | **Rust** (stable toolchain, edition 2024, pinned via `rust-toolchain.toml`) |
| Desktop shell | **Electron** (main + preload + sandboxed renderer) |
| Desktop UI | **React + TypeScript**, built with Vite (`electron-vite`) |
| Desktop ↔ core | Electron main spawns the bundled `ratchet` binary as a **sidecar** (`ratchet serve --sidecar`); main talks to it over authenticated loopback HTTP + WebSocket. The renderer never sees the token or the socket. |
| Storage | SQLite through `rusqlite` with the `bundled` feature; **ledger schema v9 carried over unchanged** |
| Behavior contract | A black-box **oracle E2E suite** that passes against the Python binary first, then against the Rust binary |
| Repository | Separate repo (`relay-rewrite`). The Python code stays in `utkuvibing/relay`, feature-frozen, as the reference implementation; the oracle suite pins it by commit. It is archived at cut-over (R9). |

### Rejected alternatives

* **Tauri instead of Electron:** smaller installers, but we choose Electron for
  a uniform Chromium runtime on every OS (no WebView2/WebKitGTK differences),
  its mature updater/signing tools, and the size of its ecosystem.
  Installer size (~90–120 MB) is an accepted cost.
* **napi-rs native addon in Electron main:** rejected. It ties the core to
  Electron's Node ABI (a rebuild on every Electron upgrade), puts a
  long-running tokio runtime and runner child processes inside the UI
  process, and means a runner crash can take the window down. A sidecar
  keeps the desktop app, the CLI and headless server mode on **one binary
  and one code path**.
* **Go:** viable, but Rust's stricter type system fits the existing
  pyright-strict discipline better, and the compiler catches more
  agent-written defects at build time.
* **Freezing the Python code:** addresses none of the startup or size
  problems.

## 2. Target repository layout

```text
relay-rewrite/                          # repo root
├── Cargo.toml                          # [workspace], shared version + lints
├── rust-toolchain.toml
├── reference.toml                      # pinned reference impl (repo + commit)
├── crates/
│   ├── ratchet-domain/     # ids, enums, records, state machine, evidence rules,
│   │                     # stage policy, protocol model, review/finding types.
│   │                     # No I/O, no tokio, no rusqlite.
│   ├── ratchet-store/      # rusqlite store, schema v9 + migrations, append-only
│   │                     # triggers, EvidenceStore, event log writer
│   ├── ratchet-config/     # ratchet.yaml + protocols/*.yaml loading & validation,
│   │                     # workspace discovery, env/.env secret resolution
│   ├── ratchet-runner/    # process runtime, discovery, env policy,
│   │                     # sanitization, capabilities, conformance, adapters
│   │                     # (claude_code, codex_cli, antigravity_cli)
│   ├── ratchet-providers/  # API-backed adapters (openai_compatible, …)
│   ├── ratchet-engine/     # orchestrator, build driver + fix loop, continue,
│   │                     # bus, delivery, resolver, policy, protocol runner,
│   │                     # rooms, room graph/context/freeze, provenance
│   ├── ratchet-ops/        # THE facade: one typed operation per user action;
│   │                     # every transport goes through it (App. E.3)
│   ├── ratchet-api/        # wire DTOs (serde) + TS type generation (ts-rs)
│   ├── ratchet-server/     # axum REST + WebSocket on loopback; sidecar mode
│   └── ratchet-cli/        # clap; builds the `ratchet` binary
├── apps/
│   └── desktop/
│       ├── package.json
│       ├── electron.vite.config.ts
│       ├── electron-builder.yml
│       └── src/
│           ├── main/         # sidecar lifecycle, API client, IPC handlers,
│           │                 # event bridge, updater, window/security policy
│           ├── preload/      # contextBridge: typed window.ratchet API
│           ├── renderer/     # React app
│           └── shared/
│               └── api/      # generated TS types (from ratchet-api) — never hand-edited
├── e2e/                      # oracle suite (Rust integration-test crate)
│   ├── Cargo.toml
│   ├── fakes/                # fake runner + fake OpenAI-compatible server
│   ├── fixtures/
│   └── tests/
├── protocols/                # bundled protocol YAML (embedded via include_str!)
└── docs/                     # SPEC.md (owned here) + plans/
```

Crate dependency direction (enforced by an architecture test, like the
reference repo's `tests/test_architecture.py`):

```text
ratchet-cli ────┐   (ratchet-cli may also use ratchet-domain vocabularies)
ratchet-server ─┴─► ratchet-ops ─┬─► ratchet-engine ─┬─► ratchet-runner ──┐
                             │                 ├─► ratchet-store ────┤
                             │                 └─► ratchet-config ───┼─► ratchet-domain
                             ├─► ratchet-providers ──────────────────┤
                             ├─► ratchet-runner (adapter registry)  │
                             └─► ratchet-api ────────────────────────┘

apps/desktop ── HTTP/WS ──► ratchet-server (sidecar); no Rust linkage
ratchet-e2e, xtask ── depend on no ratchet crate (black-box by construction)
```

The allowed edges are the `ALLOWED` table in `xtask/src/arch.rs`;
`cargo xtask arch` fails on any other internal edge.

* `ratchet-domain` depends on nothing internal. It also defines the
  transport-neutral `Agent` trait, so adapters (in `ratchet-runner` and
  `ratchet-providers`) and the engine meet on a type neither of them owns.
* `ratchet-ops` builds the concrete adapter registry and hands the engine
  `Arc<dyn Agent>` values. `ratchet-engine` never depends on
  `ratchet-providers`, and it uses `ratchet-runner` only for the process
  runtime (Ratchet-owned verification tool runs), never for adapter modules.
* Vendor product names appear only in `ratchet-runner/src/adapters/*`,
  `ratchet-providers/src/*`, configuration values and their tests
  (App. C.1 carried over).

## 3. Rust technology choices

| Concern | Crate(s) | Notes |
| --- | --- | --- |
| Async runtime | `tokio` (multi-thread) | one runtime per process |
| SQLite | `rusqlite` (`bundled`) | WAL mode; one writer connection plus a read pool; transactions mirror the current Tx boundaries exactly |
| Serialization | `serde`, `serde_json` | canonical JSON artifacts (fix packets, loop reports, baseline manifests) must stay byte-identical to Python: sorted keys, same separators — proven by the oracle suite |
| YAML | `yaml-rust2` event parser (decided in R1) | `ratchet-config::yaml` ports PyYAML `safe_load` resolution on top of it (YAML 1.1: plain `yes`/`on` are booleans, `0x1F`/`1:30` ints, the scalar style decides) and `safe_dump` scalar styling; validation is hand-written to reproduce pydantic's coercions, error order and wording. `serde_yaml` is unmaintained. |
| CLI | `clap` (derive) | command/flag surface identical to the Python CLI |
| Terminal output | `anstream` + `anstyle`, small in-house table renderer | replaces `rich`; `--json` output byte-identical, human output content-identical (§8 Text mode) |
| HTTP client | `reqwest` (`rustls-tls`, no OpenSSL) | API adapters |
| HTTP server | `axum` + `tower-http` | REST + WebSocket |
| Errors | `thiserror` (libraries), `anyhow` only in `ratchet-cli` main | |
| Logging | `tracing` | never logs secrets; sanitization rules from `ratchet/runner/sanitization.py` ported verbatim |
| Hashing | `sha2` | baseline blobs/manifest digests |
| IDs | `uuid` v4, rendered as 32-char lowercase hex | same format as Python `uuid.uuid4().hex` |
| Time | `time` crate, RFC 3339 UTC | same string format as Python-written rows |
| Windows process tree | `windows-sys` (Job Objects, `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) | direct port of `ratchet/runner/process.py`; `taskkill /T /F` fallback kept |
| POSIX process tree | `rustix`/`nix` (`setsid`, `killpg`) | graceful → hard → tree ladder unchanged |
| Property tests | `proptest` | replaces hypothesis for the invariants suite |
| TS type generation | `ts-rs` | `ratchet-api` DTOs → `apps/desktop/src/shared/api/*.ts`; CI fails on drift |

Workspace lints: `unsafe_code = "deny"` everywhere except platform FFI
modules, each confined to one `#[allow(unsafe_code)]` module with a
`// SAFETY:` comment on every block: `ratchet-runner::process::windows`
(Job Objects) and `ratchet-config::identity::windows_case` (CPython's
`normcase` calls `LCMapStringEx(LOCALE_NAME_INVARIANT, LCMAP_LOWERCASE)`;
its table differs from Unicode lower-casing, e.g. `İ` stays, so the same
API is called rather than approximated). `clippy::pedantic` warnings are
advisory; `cargo clippy -- -D warnings` is the CI gate.

## 4. Core design notes (port rules)

The rewrite is a **behavior-preserving port**, not a redesign. The Python
module map (paths in `utkuvibing/relay` at the pinned commit) carries over
one-to-one unless noted:

| Python | Rust |
| --- | --- |
| `ratchet/storage/{db,models,store,events}.py` | `ratchet-store` (+ record types in `ratchet-domain`) |
| `ratchet/core/state_machine.py`, `evidence.py`, `stage_policy.py`, `stage_facts.py`, `protocols.py`, `reviews.py`, `finding_integrity.py` | `ratchet-domain` |
| `ratchet/core/orchestrator.py`, `build_ledger.py`, `baseline.py`, `driver.py`, `bus.py`, `delivery.py`, `resolver.py`, `policy.py`, `protocol_*.py`, `room*.py`, `decision_*.py`, `stage_signals.py`, `permissions.py` | `ratchet-engine` |
| `ratchet/runner/*` | `ratchet-runner` |
| `ratchet/agents/{claude_code,codex_cli,antigravity_cli}.py` | `ratchet-runner/src/adapters/` |
| `ratchet/agents/openai.py` | `ratchet-providers` |
| `ratchet/agents/{base,errors}.py` | `ratchet-domain` (trait `Agent`, request/response, errors) |
| `ratchet/agents/{config,factory,registry}.py`, `ratchet/core/agent_factory.py` | `ratchet-ops` (settings resolution, adapter registry, factory) |
| `ratchet/context/*` | `ratchet-config` |
| `ratchet/server/operations.py` | `ratchet-ops` |
| `ratchet/server/app.py` | `ratchet-server` |
| `ratchet/cli/*` | `ratchet-cli` |

Rules:

1. **Ledger compatibility.** Schema v9 DDL, trigger names, column types, enum
   string values and JSON column shapes are copied verbatim. The v1–v9
   migration statements are generated from the reference
   (`cargo xtask gen-migrations`, drift-checked in CI) and only the v8
   finalizer is ported by hand. Timestamps are written in Python's
   `isoformat()` text, and `ratchet.yaml`/`profile.yaml` in Python text mode
   (CRLF on Windows). A ledger written by Python opens in Rust and vice versa
   (`oracle_cross_ledger`). New columns after R9 go through the normal
   migration path (`SCHEMA_VERSION` 10+).
2. **Transactions.** Every atomic unit in the Python code (e.g. structured
   review PASS + evidence + approval + transition; DIFF artifact +
   `IMPLEMENTATION_PRODUCED`; the pre-provider Tx1 with
   `BUILD_RUN_DISPATCHED`/`MESSAGE_DELIVERED`) stays one SQLite transaction.
   `ratchet-store` exposes `Store::tx(|tx| …)`, and engine code only mutates
   through a `&Tx`.
3. **State machine.** `TaskStateMachine` stays bound to `(task_id, store)` and
   accepts no evidence arguments (App. A.1). Transitions are a `match` over
   `(TaskState, TaskState)` with gates resolved from the store.
4. **Agent trait.** An object-safe trait (`run` returns a boxed future, so
   agents live behind `Arc<dyn Agent>` in the registry) with
   `family() -> ExecutionFamily`,
   `capabilities()`, `run(RunRequest) -> Result<RunOutcome, AgentError>`.
   Adapters never touch the store.
5. **Process runtime.** `LaunchSpec`/`ProcessOutcome` semantics are unchanged:
   prompt via stdin (never argv), bounded capture with drain-discard,
   deadline ladder, tree guarantee. On Windows the runtime also sets
   `CREATE_NO_WINDOW` so runner children never flash a console when launched
   from the desktop sidecar.
6. **Crash-safe baselines.** The staging → fsync → atomic rename → ledger pin
   order from P6.3 is kept exactly; `std::fs::rename` over a directory on
   Windows uses `MoveFileExW` semantics already covered by the current tests.
7. **No new behavior during R1–R8.** Features, flags and output changes wait
   until parity. A reference bug found while porting is **not** fixed in the
   reference repository, which is read-only for this project: the native
   build does the correct thing and the difference is recorded in §12.

## 5. Transport: `ratchet-ops`, server and sidecar

`ratchet-ops` exposes one async method per user action, typed with `ratchet-api`
DTOs: `init`, `ask`, `build`, `continue_task`, `approve`, `status`,
`history`, `inspect`, `why`, `task_create`, `message_send`, `discuss`,
`room_{create,list,resume,close,bind,ask,decide,freeze,graph}`,
`list_agents`, `events_after(last_sequence)`.

* **CLI local mode:** `ratchet-cli` calls `ratchet-ops` in-process (today's default).
* **CLI server mode:** with `RATCHET_SERVER_URL` set, `ratchet-cli` calls the same
  operations over REST (today's P9 behavior, same env vars).
* **Server:** `ratchet serve` exposes `ratchet-ops` as `/v1/*` REST plus
  `/v1/events/ws?last_sequence=N`. Loopback-only bind, required
  `Authorization: Bearer <token>`, constant-time comparison — identical to
  `ratchet/server/app.py`.

The existing endpoint set (`POST /tasks`, `POST /messages`,
`POST /discussions`, `GET /rooms/{selector}`, `GET /rooms/{selector}/graph`,
`POST /tasks/{id}/approve`, `GET /status`, `GET /agents`, `GET /events`,
`WS /events/ws`) is kept. The desktop app needs the rest of `ratchet-ops`
on the wire too, so R8 adds endpoints for `ask`, `build`, `continue`,
`history`, `inspect`, `why`, and the `room *` commands. These are
additive, versioned under `/v1`, and every one of them goes through the
same `PermissionGate` (App. C.5/C.7).

Long-running operations (`build`, `continue`, `discuss`, `ask`) return
`202 {operation_id, task_id?}` immediately; progress arrives through the
event stream, and the final result is at `GET /v1/operations/{id}`.
The synchronous CLI server-mode behavior is preserved by the client polling
or waiting on the stream.

The R8.2 set (native-only, pinned by `e2e/tests/oracle_desktop_api.rs`):

| Endpoint | Operation |
| --- | --- |
| `GET /v1/status/report` | the `ratchet status` report (`StatusReport` DTO): agent rows with model and auth statement (added after R8 for the Agents screen) |
| `GET /v1/history?limit=N` | `history` (positive `limit`, default 10) |
| `GET /v1/runs/{run_id}` | `history --full`: the run, its artifacts and events |
| `GET /v1/tasks/{task_id}` | `inspect --json` (id or unique prefix) |
| `GET /v1/decisions/{id}/why` | `why --json` |
| `GET /v1/discussions` | the recent discussions `ratchet status` lists (R8.5) |
| `GET /v1/discussions/{execution_id}` | `inspect-discussion --json` |
| `GET /v1/rooms`, `POST /v1/rooms` | `room list` (`[{room, current}]`), `room create` (201) |
| `POST /v1/rooms/{selector}/resume`, `/close`, `/seats`, `/freeze` | `room resume` (`{room, feed}`), `room close`, `room bind`, `room freeze` |
| `POST /v1/operations/{ask,build,continue,discuss,room-ask,room-decide}` | the long-running operations, always `202` |
| `GET /v1/operations`, `GET /v1/operations/{id}` | `{operation_id, kind, task_id, status, result, error}` |

An operation's `status` is `running`, `succeeded` (with `result`: the
`ratchet-api` DTO or the dump the matching CLI `--json` prints) or `failed`
(with `error: {status, code, message}`, what a synchronous request would
have answered). Request validation and lookups that can fail before work
starts (`continue`'s task, `discuss`'s workspace protocol) answer
synchronously. The registry lives as long as the server; a restarted
sidecar starts empty, and the ledger and event stream remain the record.
`discuss` with `resume` resumes a discussion, which the P9
`POST /discussions` never offered.

### Sidecar mode

```text
ratchet serve --sidecar --workspace <path>
```

* Binds `127.0.0.1:0` (OS-assigned port).
* Reads the bearer token as the first line of **stdin** (never argv or env,
  so it doesn't show up in process listings).
* Prints exactly one JSON line to stdout when ready:
  `{"event":"ready","port":<u16>,"schema_version":9,"version":"<semver>"}`.
* `--workspace` is required with `--sidecar`; `--host`, `--port` and
  `RATCHET_SERVER_TOKEN` don't apply. Refusals (empty token, uninitialized
  workspace, invalid configuration) print `ERROR <message>` on stdout
  instead of the ready line and exit 1, like `ratchet serve`.
* Exits when stdin reaches EOF, i.e. the parent died. This is the orphan
  guard on every platform: on exit the sidecar tears down its running
  runner children through the normal process-runtime ladder. Operations
  in flight record nothing further, so the ledger looks exactly as after
  a crash (`ratchet continue --settle-interrupted` applies). On Windows
  every runner child is already in a kill-on-close Job Object owned by the
  sidecar, so even a hard sidecar kill takes the runner trees with it.
* One sidecar per open workspace; the desktop app may open several
  workspaces, each with its own sidecar.

## 6. Desktop app (Electron + React)

### Process model

```text
┌──────────── Electron main (Node) ─────────────┐
│ SidecarManager  spawn / ready / restart / stop│
│ RatchetClient     REST (undici) + WS (ws)        │
│ IpcHandlers     validate → RatchetClient         │
│ EventBridge     WS events → webContents.send   │
│ Updater         electron-updater (GH Releases) │
└──────────┬──────────────────────────┬─────────┘
           │ contextBridge (preload)  │ stdin token / stdout ready
┌──────────▼─────────┐        ┌───────▼────────────────────┐
│ Renderer (React)   │        │ ratchet serve --sidecar      │
│ sandbox, no Node   │        │ (the same binary as CLI)   │
└────────────────────┘        └────────────────────────────┘
```

### Security baseline (non-negotiable)

* `contextIsolation: true`, `sandbox: true`, `nodeIntegration: false`,
  `webSecurity: true` on every `BrowserWindow`.
* The renderer loads only the bundled `app://` (custom protocol) or the Vite
  dev URL in development; `will-navigate` and `setWindowOpenHandler` deny
  everything else, and external links open through `shell.openExternal`
  after an allow-list check.
* Strict CSP: `default-src 'self'; script-src 'self'; connect-src 'self'`
  (and `style-src 'self'`: no dependency may inject `<style>` elements).
  The renderer has **no** network access to the sidecar.
* The preload exposes one frozen object, `window.ratchet`, whose methods map
  1:1 to `ratchet-ops`; each IPC handler checks that the call comes from the
  app's own frame and validates its input with a `zod` schema
  (`apps/desktop/src/shared/ipc.ts`, next to the REST mapping) before
  forwarding. Calls resolve to `{ok, …}` results and never throw across the
  bridge. Response DTOs are TypeScript types generated from `ratchet-api` by
  ts-rs (`cargo xtask ts-types`, CI job `ts-types-drift`); the request
  bodies are small and stay hand-written in `zod`.
* Secrets: the desktop app never stores API keys. It shows which variables
  are "configured / not configured" (same as `ratchet status`). An optional
  later feature may store keys in the OS keychain (`safeStorage`) and inject
  them into the sidecar's environment. That feature needs its own amendment
  because it changes App. B.3.
* Runner authentication stays with the runner (App. B.3): the desktop app
  may *launch* `claude login` / `codex login` in an external terminal but
  never reads or stores their sessions.
* MCP selections are stored as server names in the desktop profile, keyed by
  workspace and agent. The sidecar resolves the selected names against the
  CLI registry for runs with a write grant. Codex uses its directly registered
  servers. Claude Code receives an explicit per-run configuration.

### Renderer stack

* React 19 + TypeScript (strict) + Vite.
* Data: TanStack Query for request/response operations, plus an event-store
  hook fed by `window.ratchet.onEvent`, which keeps `last_sequence` and resumes
  after sidecar restarts (gaps are valid, as today).
* Routing: TanStack Router (file-based).
* Styling/components: Tailwind CSS + shadcn/ui (Radix primitives, copied
  into the repo). Screens, routes, tokens and interaction rules:
  `docs/plans/r8.3-desktop-design.md`.
* Screens (v1 desktop scope = parity with the CLI, nothing more):
  workspace picker/init, Rooms list + Room feed + seats, discussion view,
  build/task timeline (stages, attempts, verification, review findings,
  fix loop), approval inbox (`approve` is a deliberate, confirmed click
  that records `human:<name>`), `why` provenance graph, agents/config
  status, history/inspect.

### Packaging

* `electron-builder`: NSIS installer (+ portable exe) on Windows, `.dmg`
  (universal) on macOS, AppImage + `.deb` on Linux.
* The platform's `ratchet` binary ships in `extraResources/bin/`; the app
  resolves it relative to `process.resourcesPath`. The installer also offers
  to put that same binary on `PATH`, so the desktop install doubles as a CLI
  install.
* Auto-update: `electron-updater` against GitHub Releases, signed feeds
  only.
* Code signing is required for public releases: Windows Authenticode
  (EV or Azure Trusted Signing) for both the Electron exe and the bundled
  `ratchet.exe`; macOS Developer ID + notarization + hardened runtime (the
  sidecar is signed as a nested binary).

As built in R8.6: `apps/desktop/electron-builder.config.cjs` (JavaScript,
so signing is chosen from the environment: Azure Trusted Signing when its
endpoint is set, else signtool / Developer ID from `CSC_LINK`; `signExts`
signs the bundled `ratchet.exe`). `npm run dist` stages the release `ratchet`
binary (`scripts/stage-sidecar.mjs`) and builds the installers;
`tests/e2e/packaged.spec.ts` checks that the packaged app drives its
bundled sidecar. The manual `package.yml` workflow builds all three
platforms (a `lipo` universal sidecar on macOS) and uploads the
installers as artifacts, marked `-unsigned` without signing secrets; it
never publishes. The updater runs only in builds made with
`RATCHET_SIGNED_BUILD=1`. Not yet: the installer's `PATH` offer (an
install/uninstall cycle has to be tested on clean machines first).

Added in R9: one staged sidecar per arch (`resources/bin/<arch>`, packed
through `extraResources` `${arch}`), and Windows/Linux build an installer
for every staged arch (NSIS installers per arch and one for both, all in
`latest.yml`; a portable exe and an AppImage/`.deb` per arch); the macOS build adds a universal `.zip`
because `electron-updater` updates a macOS app from the zip, not the dmg;
the app icon is `apps/desktop/build/icon.png`. Windows certificate signing
reads `WIN_CSC_LINK` so it can coexist with the macOS `CSC_LINK`.

## 7. CLI distribution

* `cargo-dist` produces per-target archives, shell/PowerShell installers,
  a Homebrew formula and checksums from the same release tag.
  As built in R9: `cargo xtask dist-cli` instead of `cargo-dist` (no
  extra tool, runs on every developer machine, and the workflow keeps
  pinned action SHAs): one `ratchet-vX.Y.Z-<target>` `.zip`/`.tar.gz` per
  target with README, LICENSE and CHANGELOG, a `.sha256` each and one
  `SHA256SUMS` per release; `cargo xtask smoke-cli` runs the unpacked
  binary. Install scripts, Homebrew, winget and the musl build come after
  the first release.
* Targets: `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`,
  `x86_64-apple-darwin`, `aarch64-apple-darwin`,
  `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`
  (plus `x86_64-unknown-linux-musl` for a fully static Linux build).
* winget manifest submitted from the Windows artifact.
* Release profile: `lto = "thin"`, `codegen-units = 1`, `strip = true`.
  Keep the default `panic = "unwind"`: the server must be able to catch a
  panic per request instead of losing the whole process.

## 8. Oracle E2E suite (behavior freeze)

AGENTS.md prefers E2E tests and repeatable artifacts. The rewrite depends
on this suite.

* Location: `e2e/`, a Rust integration-test crate (it outlives the Python
  code).
* Reference pin: `reference.toml` at the repo root names exactly one
  commit:

  ```toml
  [reference]
  repository = "https://github.com/utkuvibing/relay"
  commit = "baeef7f3ef7d50585d8183c4550dd22d3250b1ed"  # main after PR #38
  python = "3.13"
  ```

  CI checks that repository out at that commit (public repo, no token
  needed) into `.reference/`, runs `uv sync --locked`, and uses the
  resulting `ratchet` entry point. Locally, `RATCHET_REFERENCE_DIR` points at
  an existing checkout, and `cargo xtask reference` verifies it is at the
  pinned commit.
* Running it: `cargo xtask oracle --target reference|rust [-- <test filter>]`
  resolves the binary (reference checkout, or a fresh `cargo build` of
  `ratchet-cli`) and runs the `ratchet-e2e` tests with `RATCHET_BIN`,
  `RATCHET_TARGET` and `RATCHET_ORACLE_OUT` set. `cargo xtask parity` then diffs
  `e2e/out/rust` against `e2e/out/reference`.
* Native-only oracles (from R8): behavior the reference doesn't have
  (sidecar mode, the R8 endpoints) is pinned by tests started with
  `Oracle::native`. They are skipped on the reference target, and their
  artifacts carry `"native_only": true`, so `cargo xtask parity` counts
  them but compares nothing.
* Slice gate: each test declares the slice at which Rust must pass it
  (`Oracle::start(name, Slice::R1)`). `ratchet_e2e::RUST_COMPLETED` names the
  last completed slice; each slice's PR bumps it. Tests of later slices
  return early on the Rust target, and the reference target always runs
  everything.
* Each test runs in a fresh temp workspace (under `target/tmp`, with its own
  `ratchet.yaml`, `.ratchet/`, `HOME`, `TEMP`) and an explicit environment. The
  host environment never leaks in: the only inherited variables are the OS
  floor needed to start processes (`PATH`, `SYSTEMROOT`, …). Tests drive
  the **public surface only** — CLI args/stdout/exit code, REST/WS, files —
  and then inspect the SQLite ledger with a read-only connection.
* Fakes (no network, no real runner):
  * `fake-runner` — one Rust binary that imitates the runner CLIs from a
    scripted fixture. Runner children only get an allow-listed environment,
    so the script path travels through argv
    (`extra_args: ['--fake-script', <path>]`), and the binary is wired in
    through the existing `executable_path` config field. The script can make
    the fake record what it received (argv, stdin, environment keys, cwd).
    That record is how "the prompt never rides argv" and "provider keys
    never reach a runner child" are asserted. `--version`, `login status`
    and a grandchild mode (for tree-kill tests) are built in.
  * `fake-openai` — an in-process loopback HTTP server that serves scripted
    chat-completion responses and records method, path, `Authorization`
    and JSON body of each request.
* Normalization: 32-hex ids become `<id:N>` (numbered by first appearance,
  with the ledger normalized first), 8-hex prefixes of known ids become
  `<id:N:8>`, ISO-8601 timestamps become `<ts>`, and registered paths and
  literals (workspace, home, temp root, fake binaries, ports) become named
  placeholders in every spelling (native, forward-slash, lower-case,
  JSON-escaped).
* Timing-dependent content (R3): verification output's `duration=…s` is
  replaced, and every 64-hex SHA-256 digest becomes one un-numbered
  `<sha256>` placeholder, because digests of timing-bearing content differ
  on every run. Build oracles therefore re-derive each pinned digest
  (review subjects, review output, fix packet → review record, baseline
  manifest pin, content-addressed blobs) and assert it directly. Step argv
  is normalized too; the workspace listing excludes `.git/` and is sorted
  after normalization.
* Output comparison modes. **Exact**: machine output (`--json`, REST
  bodies) must match after normalization; stream line terminators are
  presentation, so `\r\n` compares as `\n` (Python's text-mode stdout
  writes CRLF on Windows, a native binary LF). **Text**: human output (rich
  tables and panels in the reference) is compared after dropping
  box-drawing characters and collapsing whitespace. Layout may differ
  between implementations; content and its order may not. Panels fold long
  lines at the console width, so a test whose panels carry long
  single-line JSON sets a width that never folds (a fold inside a random
  id defeats id normalization).
* Artifact: each run writes `e2e/out/<target>/<test>.json`: every step's
  argv, exit code and normalized stdout/stderr, the workspace file listing,
  captured file contents (byte-exact, e.g. `ratchet.yaml`, `profile.yaml`),
  the ledger dump (schema DDL, `user_version`, all rows) and observed fake
  traffic. CI uploads both targets' trees, and the parity job diffs them.
  **The diff must be empty.**
* Determinism: two reference runs of the suite must produce identical
  artifact trees. This was checked when R0 landed; re-check it whenever the
  normalizer changes.
* Coverage checklist (the parity gate): every CLI command and flag in
  `ratchet --help` trees; every REST/WS endpoint; the four build outcomes
  (PASS gated, PASS direct, budget_exhausted, no_workspace_change);
  `continue` from every persisted stage boundary including
  `--settle-interrupted`; discussion protocol happy path + escalation;
  every Room command; `why` including missing historical links; runner
  timeout + tree-kill (fake runner spawns a grandchild); sanitization of
  secrets in failure output; ledger opened cross-implementation.

The reference repo's unit/invariant tests under `tests/` are not ported
file-for-file.
Their invariants move to `proptest` suites in the owning crate only where an
invariant can't be seen through E2E (App. A.1 evidence rules,
append-only triggers, state-machine transition table).

## 9. Slice order

Each slice is merged only when its oracle tests are green on **both**
implementations and the parity diff is empty. Slice labels use `R` so they
don't collide with the §27 `P` phases.

| Slice | Scope | Exit gate |
| --- | --- | --- |
| **R0** ✅ | Repo bootstrap (branch protection, `reference.toml`), Cargo workspace, toolchain pin, lints, CI matrix (Win/macOS/Linux), architecture test, `e2e/` runner + fakes, oracle tests for `init`/`status`/`ask` written and green on the reference | suite runs against the pinned reference in CI; Rust `ratchet --version` builds on all targets |
| **R1** ✅ | `ratchet-domain` + `ratchet-store` + `ratchet-config`: schema v9, migrations, triggers, config loading; `ratchet init`, `ratchet status` (for workspaces without tasks, discussions or a current Room; those panels arrive with R3, R5 and R6, and until then `status` refuses them with exit 2) | oracle `init`/`status` green on Rust; Python↔Rust ledger round-trip test |
| **R2** ✅ | `ratchet-runner` process runtime (Job Object / process group tree kill) + discovery + env policy + sanitization + the three adapters; `ratchet-providers` openai_compatible (reqwest, rustls); `ratchet-engine` crash-safe `run_ask`; `ratchet ask` | 15 `ask` oracles green on Rust, parity empty; covers all three runner adapters, API failure mapping, config refusals, redaction, env allowlist and tree kill |
| **R3** ✅ | The build engine. The reference's single ledger-driven driver serves one-pass builds, the fix loop and resume alike, so the old R3/R4 split was merged. Covers the state machine and evidence contract, verification tool runs, the `ratchet.review.v1` contract with canonical review records and fix packets, durable baselines and a CPython-exact `difflib` port, `derive_position`, the bounded fix loop, `ratchet build`, `ratchet continue` (incl. `--settle-interrupted`), `ratchet approve`, and `status` task panels. Stage-signal routing, role-bound signal deliverability and Room-bound tasks are refused with exit 2 until R4/R6. | 9 build oracles green on Rust, parity empty, pinned digests re-verified by the tests |
| **R4** ✅ | The conversation bus (validation matrix, reply pairing, thread depth), config role resolver, communication policy and ledger budgets, at-most-once delivery with reply materialization and recovery, and stage-signal routing inside builds: clarification/challenge/proposal exchanges resumed as same-attempt continuations, best-effort notes, planner decisions promoted to `Decision` records with plan supersession, invalid-signal diagnostics and durable escalations. Commands: `task-create`, `message-send`, `history`, `inspect`. The reference's multi-hop `driver.py` has no CLI surface (only its unit tests reach it) and is not ported; Room-scoped traffic and the P7.4 session-resume fallback stay with R6. | 11 new oracles (8 signal, 3 messaging/history) green on Rust, parity empty across all 42 |
| **R5** ✅ | Protocol definitions with their frozen v1 encodings (definition, participant configuration, stage and request identities), strict protocol YAML and the bundled debate, stage admission in the bus and delivery (schedule, edges, stage budgets), the durable protocol runner, outcome observations with deduplication and escalation, the provider-free discussion view, Room creation and the open-Room fence. Commands: `discuss` (incl. `--resume` and `--json` usage envelopes), `inspect-discussion`; `status` gains the current Room and recent discussions. Room commands, Room asks and the P7.4 session-resume fallback stay with R6. | 5 discussion oracles and 2 cross-implementation handoffs green on Rust, parity empty across all 47, pinned digests re-derived by the tests |
| **R6** ✅ | Rooms, in six stacked steps. R6.1 lifecycle, seats and the canonical feed (`create/list/resume/close/bind`). R6.2 `room ask` with the P7.4 participant context and the session-resume fallback (`RUN_SESSION_RESUME_REJECTED`, `MESSAGE_DELIVERY_FALLBACK`). R6.3 `room decide` and canonical Room decisions, with shared decision-citation checks. R6.4 `room freeze`, Room-bound builds (freeze chain edges, Room findings, seat-routed signals, `room_closed` escalations, `ROOM_PLAN_REVISED`) and the plan-chain resolver. R6.5 `room graph`. R6.6 `message-send --room`. | 9 Room oracles and 1 cross-implementation test green on Rust, parity empty across all 56 |
| **R7** ✅ | In three steps. R7.1 decision provenance and `ratchet why` (text and `ratchet.decision.provenance.v1` JSON, read-only ledger, gaps for missing historical links). R7.2 `ratchet serve` with the current P9 endpoints, FastAPI-exact refusal and validation bodies, and the replayable event WebSocket. R7.3 CLI server mode (`RATCHET_SERVER_URL`: `status`, `task-create`, `message-send`, `approve`, `room graph`, `discuss`). | 10 new oracles green on Rust; full P0–P9 suite parity empty across all 66 |
| **R8** ✅ (locally) | In six steps, Rust first. R8.1 sidecar mode (`ratchet serve --sidecar`). R8.2 the endpoint additions (§5) and `202` operations. R8.3 the desktop design pass. R8.4 `apps/desktop` shell: SidecarManager, RatchetClient, IPC + `zod`, security baseline. R8.5 screens. R8.6 packaging and signed installers in CI. Behavior the reference doesn't have is pinned by native-only oracles (§8). Desktop E2E with Playwright-for-Electron against fakes | desktop E2E green on Win/macOS/Linux; signed installers built in CI. Met on Windows locally (oracles, parity, desktop unit + E2E, packaged smoke test, unsigned installers); macOS/Linux and the signed CI build wait for Actions minutes and signing accounts |
| **R9** 🚧 | Cut-over: release pipeline (cargo-dist + electron-builder) live, README/Quick start final, `v0.2.0` published from this repo; `utkuvibing/relay` gets a final README pointer and is archived; repo naming decided (§12) | first public signed release. Done locally: `release.yml`, `cargo xtask release-check/dist-cli/smoke-cli`, per-arch sidecars, app icon, version `0.2.0`, CHANGELOG, LICENSE, README Install/Quick start, `docs/RELEASING.md`. Waiting on the owner: signing secrets, arm64 runners, a dry run, the tag, publishing the draft, repo naming and archiving the reference |

After R9, the §27 roadmap continues on the Rust codebase (P10 MCP via the
`rmcp` crate as another `ratchet-ops` transport, P11, P12 TUI via `ratatui`
as another `ratchet-ops` client).

## 10. CI/CD changes

* `ci.yml`: `rust` (fmt, clippy `-D warnings`, `cargo test --workspace` on
  ubuntu/windows/macos), `oracle-reference` (pinned checkout from
  `reference.toml`), `oracle-rust`, `oracle-parity` (artifact diff),
  `ts-types-drift`, and from R8 `desktop` (typecheck, lint, unit tests,
  Playwright-Electron E2E). The reference repo's own CI is not touched.
* `release.yml` (from R9): the reference repo's lineage gate and tag/version
  parity gate are carried over; version parity checks `Cargo.toml`
  `[workspace.package].version` **and** `apps/desktop/package.json`
  `version`. Jobs: cargo-dist build
  matrix → sign → electron-builder matrix (downloads the signed `ratchet`
  binaries) → sign/notarize → smoke (installed CLI `init` + `status` in a
  temp dir; desktop app launches and reaches sidecar `ready`) → publish
  release + update feed.
* Pinned action SHAs, `persist-credentials: false` and least-privilege
  `permissions:` are kept as today.
* As built in R9: `release.yml` jobs `gate` (lineage; `cargo xtask
  release-check`: tag == Cargo.toml == package.json == package-lock.json,
  no `-dev`, a dated CHANGELOG section that becomes the notes), `ci` (the
  whole `ci.yml` through `workflow_call`), `cli` (six targets, signed,
  archived, smoked), `desktop` (installers from those binaries, packaged
  smoke), `publish` (tag only; refuses `-unsigned` artifacts; a **draft**
  release the owner publishes). A manual run is a dry run.
  `docs/RELEASING.md` is the runbook.

## 11. Risks

| Risk | Mitigation |
| --- | --- |
| Behavior drift during the port | oracle suite + empty parity diff are hard gates per slice; no new features until R9 |
| Canonical JSON byte drift (digests, fix packets) | dedicated oracle assertions on artifact bytes and digests; one canonical-JSON helper in `ratchet-domain` |
| Windows process-tree edge cases | port the Job Object code 1:1; grandchild-kill oracle test on `windows-latest` |
| Sidecar orphaning | stdin-EOF exit + Job Object on Windows; test kills Electron main with SIGKILL/TerminateProcess and asserts that no `ratchet`/fake-runner process is left |
| Electron attack surface | security baseline in §6 is enforced by a test that inspects `webPreferences`, and by the Electronegativity scanner in CI |
| Installer trust (SmartScreen/Gatekeeper) | signing certificates provisioned before R8.6; unsigned builds are never published |
| Two implementations to maintain until R9 | shortest-path slice order; the reference repo is feature-frozen from R0 |
| Reference pin drifts from the reference repo's `main` | the pin moves only with a PR here that also passes parity; this project never changes the reference repo |

## 12. Known divergences

Places where the port deliberately differs from the reference. Each needs
a decision: fix the reference (oracle test first), or accept it here.

| Since | Behavior | Reference | Native | Plan |
| --- | --- | --- | --- | --- |
| R1 | `init` / `status` with an invalid `ratchet.yaml` | uncaught `ConfigError`: rich traceback on stderr, exit 1 | `ERROR <same message>` on stdout, exit 1 | accepted: reference bug, stays in the reference |
| R1 | YAML syntax error text in `ConfigError` | PyYAML's error text after `invalid YAML — ` | `yaml-rust2`'s error text | accepted: the prefix and exit code match, parser diagnostics can't |
| R1 | long `profile.yaml` scalars | PyYAML folds plain/quoted scalars past column 80 | no folding | accepted until a real profile value reaches 80 columns; oracle would catch it |
| R2 | model output containing rich markup (`[x]`, `[/x]`) in `ask` | rich interprets it: tags vanish, an unmatched closing tag crashes the command | printed verbatim | accepted: reference bug, stays in the reference |
| R2 | a UTF-8 character split across two 64 KiB reads of runner output | decoded per chunk: two U+FFFD | decoded incrementally: the character | accepted (the native behavior is the correct one; outputs rarely hit it) |
| R8 desktop | Claude Code exits nonzero with a JSON error result on stdout | reports a generic abnormal exit | reports the sanitized error result, including usage-limit reset details when present | accepted: reference bug, stays in the reference |
| R8 desktop | a Room seat with its own model (`model` beside `agent` and `role` in `members_json`, set from the desktop app) | has no seat model: reads such a ledger, ignores the field, and drops it when it rewrites the Room | the seat's model overrides the agent's configured one; session resume only reuses a session of the same model | accepted: native-only, written only when a seat model is chosen, so ledgers without one stay identical |
| R2 | CLI usage errors and `--help` text | typer/click wording | clap wording | accepted: exit code 2 matches; usage text is not a contract |
| R2 | `ask` panel width on an interactive terminal | the terminal width | `COLUMNS`, else 80 | accepted until a terminal-size dependency is justified; content is unaffected. Non-interactive output matches rich exactly, including its Windows `legacy_windows` column (R4) |
| R4 | artifact content with rich markup in `history --full` panels | interpreted like `ask` output (R2) | printed verbatim | accepted: same reference bug as R2 |
| R5 | a Room name with rich markup in the `status` Current Room line | interpreted like `ask` output (R2) | printed verbatim | accepted: same reference bug as R2 |
| R6 | a Room name with rich markup in the `room list` table | interpreted like `ask` output (R2) | printed verbatim | accepted: same reference bug as R2 |
| R6 | a Room finding's source check (`room graph`, `finding:` citations in `room decide`) | requires the review artifact's `room_id` to equal the finding's Room, which no real review artifact has (the build writes them task-scoped): `room graph` refuses every Room with findings, `finding:` citations never validate | binds the task-scoped review artifact through its Room-bound task (a Room-scoped artifact must still match) | accepted: reference bug, stays in the reference; `cross_room_graph_lists_review_findings` pins both sides |
| R4 | stdout line endings of machine output on Windows | CRLF (Python text-mode stdout) | LF | accepted: presentation only; the oracle compares streams with `\r\n` as `\n` (§8) |
| R7 | `ratchet serve` log output | uvicorn's startup, shutdown and per-request access lines on stderr | one startup line on stderr, no access log; a port already in use prints `ERROR cannot bind …`, exit 1 | accepted: logs are not a contract and the oracle does not observe them |
| R3 | a pinned baseline that is corrupt when `ratchet build` reaches a dispatch (only possible after tampering mid-build) | uncaught `BaselineIntegrityError`: traceback, exit 1 | `ERROR <message>`, exit 1 | accepted: `ratchet continue` refuses it identically in both |

## 13. Open decisions

Recorded here and resolved in the slice that needs them:


* ~~R8.3: desktop visual design~~ — settled in
  `docs/plans/r8.3-desktop-design.md` (router and styling were settled
  when R8 started: TanStack Router, Tailwind + shadcn/ui; §6).
* Before the first signed build: the Windows signing provider (EV
  certificate vs Azure Trusted Signing) and an Apple Developer ID. The
  config accepts either Windows option from secrets; the choice and the
  accounts are the owner's.
* R9: repository naming. Either keep `relay-rewrite` or rename it to
  `ratchet` after renaming the old repo (e.g. `ratchet-python`) and archiving
  it; GitHub redirects the old URLs.
* Post-R9: OS-keychain key storage (needs an App. B.3 amendment).
