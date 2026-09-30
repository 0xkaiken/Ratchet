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

Planning done, implementation not started (slice R0 next).

| Slice | Scope |
| --- | --- |
| R0 | Workspace, CI, oracle suite skeleton |
| R1–R7 | Port the core, CLI and server to Rust (P0–P9 behavior) |
| R8 | Sidecar mode + Relay Desktop |
| R9 | Cut-over, first signed release |

## Documents

- [`docs/plans/native-rewrite-plan.md`](docs/plans/native-rewrite-plan.md):
  architecture, technology choices, oracle strategy, slices, distribution.
- [`docs/SPEC.md`](docs/SPEC.md): the product specification. Appendix E
  covers the native runtime and desktop distribution.
- [`AGENTS.md`](AGENTS.md): working rules for coding agents in this repo.

## License

MIT
