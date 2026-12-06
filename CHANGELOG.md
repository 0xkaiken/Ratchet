# Changelog

All notable changes to Relay's native build. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project
uses [Semantic Versioning](https://semver.org/). A release's section is its
GitHub release notes (`cargo xtask release-check --notes-out`).

## [Unreleased]

## [0.2.0] - 2026-11-21

The first release of the native rewrite: one dependency-free `relay`
executable and Relay Desktop, replacing the Python implementation
(`utkuvibing/relay`), whose behavior it matches command for command.

### Added

- `relay` CLI (Rust) for Windows, macOS and Linux with the full P0–P9
  surface: `init`, `status`, `ask`, `build`, `continue`, `approve`,
  `task-create`, `message-send`, `history`, `inspect`, `discuss`,
  `inspect-discussion`, `why`, `serve` and every `relay room` command.
- Build engine: lifecycle, verification, the review contract and the fix
  loop, with stage signals routed through the conversation bus.
- Bounded discussions from a declarative protocol (the bundled three-round
  debate or a custom YAML) that stop at their budgets with a durable
  escalation and resume from the ledger.
- Persistent Rooms: stable role seats, a canonical feed, targeted asks with
  a reconstructed participant context, decisions, a human plan freeze that
  binds a Room task, and `room graph`.
- `relay why`: decision provenance from the ledger alone.
- `relay serve`: the authenticated loopback `/v1` API with a replayable
  event WebSocket; with `RELAY_SERVER_URL` set the CLI talks to a running
  server. `relay serve --sidecar` is the process Relay Desktop drives.
- Relay Desktop (Electron + React): one sidecar per open workspace, Rooms
  (feed, seats, ask, decide, freeze, close, graph), discussions, the build
  timeline with Continue and a deliberate Approve, runs, `why`, agents and
  settings.
- Desktop: readable state, role and event labels with the CLI's literal
  word on every element; a "New" menu and Overview tiles for the four ways
  to start work; an Activity menu for background operations; an engine
  status dialog with restart.
- Desktop: the Agents screen adds and removes coding agents (Claude Code,
  Codex, Antigravity) and binds roles by editing `relay.yaml` in place,
  keeping comments and every other key, and rolls back an edit the engine
  refuses.
- Desktop: per-seat models in Rooms and MCP server selection per workspace
  and agent for runs with a write grant.
- Desktop: agent output rendered as Markdown (raw HTML shown as text,
  remote links and images never loaded) with an exact Copy.
- Installers with the release `relay` binary inside: NSIS and portable on
  Windows (x64 and arm64), a universal `.dmg` and `.zip` on macOS, AppImage
  and `.deb` on Linux (x64 and arm64). Signed builds update themselves from
  GitHub Releases.
- CLI archives with SHA-256 checksums for Windows, macOS and Linux on x64
  and arm64.

### Compatibility

- Ledger schema v9. Ledgers move freely between this release and the
  Python reference at the pinned commit (`reference.toml`).
- Deliberate differences from the reference are listed in
  `docs/plans/native-rewrite-plan.md` §12; most are reference bugs the
  native build does not reproduce (for example rich markup in model output
  is printed verbatim instead of being interpreted).

[Unreleased]: https://github.com/utkuvibing/relay-rewrite/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/utkuvibing/relay-rewrite/releases/tag/v0.2.0
