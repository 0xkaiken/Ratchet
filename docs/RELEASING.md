# Releasing Relay

A release is one `vX.Y.Z` tag on `main`. `.github/workflows/release.yml`
turns it into a **draft** GitHub release; the owner reviews the draft and
publishes it. Publishing is what makes the desktop update feed live.

## What the pipeline does

| Job | What it checks or builds |
| --- | --- |
| `gate` | The tagged commit is reachable from `origin/main`. The tag equals `[workspace.package].version` in `Cargo.toml`, `version` in `apps/desktop/package.json` and both versions in its `package-lock.json`; a `-dev` version never releases. `CHANGELOG.md` has a dated `## [X.Y.Z] - YYYY-MM-DD` section, which becomes the release notes. |
| `ci` | The whole `ci.yml` on the tagged commit: fmt, clippy, arch, tests, oracle suites on both targets, parity, ts-types drift, desktop typecheck, lint, unit and E2E tests. |
| `cli` | `relay` for six targets (Windows, macOS, Linux on x64 and arm64), signed on Windows and macOS when the secrets exist, archived with README, LICENSE and CHANGELOG plus a `.sha256`, then smoke-tested from the unpacked archive (`--version`, `init`, `status` outside the checkout) on every target its runner can execute. |
| `desktop` | Installers around those binaries: NSIS installers for x64, arm64 and both (the update feed lists all three) plus a portable exe per arch, a universal `.dmg` and `.zip` (the `.zip` is what the macOS updater downloads), AppImage and `.deb` per Linux arch; then the packaged smoke test (the built app reaches its bundled sidecar's `ready`). |
| `publish` | Tag pushes only. Refuses if any artifact is unsigned, writes `SHA256SUMS`, creates or updates the draft release. Reruns converge. |

A manual run (**Actions → Release → Run workflow**) is a dry run: every
job except the lineage check and `publish`. Use it to try the pipeline
before tagging.

Every step also runs locally:

```bash
cargo xtask release-check v0.2.0 --notes-out notes.md
cargo build --release --locked -p relay-cli
cargo xtask dist-cli --target x86_64-pc-windows-msvc --bin target/release/relay.exe --out dist
cargo xtask smoke-cli dist/relay-v0.2.0-x86_64-pc-windows-msvc.zip
cd apps/desktop && npm run dist && RELAY_PACKAGED_APP="$PWD/dist/win-unpacked/Relay.exe" npm run smoke:packaged
```

`npm run dist` builds an installer for each arch staged by
`scripts/stage-sidecar.mjs`: `RELAY_BIN_X64` / `RELAY_BIN_ARM64` name one
binary per arch, `RELAY_BIN` the binary for this machine (a universal one
on macOS), and the default is `target/release/relay`.

## Cutting a release

1. On a branch: set the version in `Cargo.toml`
   (`[workspace.package].version`) and in `apps/desktop` with
   `npm version X.Y.Z --no-git-tag-version`, run `cargo update -w`, and
   move the `CHANGELOG.md` `Unreleased` entries under
   `## [X.Y.Z] - <today>` (update the compare links at the bottom).
2. `cargo xtask release-check` passes locally. Merge the PR into `main`.
3. Optional: a manual Release run on `main` as a dry run.
4. Tag the merge commit and push the tag:

   ```bash
   git tag -a vX.Y.Z -m "Relay vX.Y.Z"
   git push origin vX.Y.Z
   ```

5. Review the draft release (files, notes, `SHA256SUMS`), then publish it.
6. Back on `main`: bump to the next `-dev` version and add an empty
   `## [Unreleased]` section.

## Owner prerequisites

The pipeline is ready; these need the repository owner's accounts and
decisions and cannot be done from code:

- **Signing secrets** (repository → Settings → Secrets → Actions). Without
  them every build is `-unsigned` and `publish` refuses.
  - Windows, one of:
    - Azure Trusted Signing: `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`,
      `AZURE_CLIENT_SECRET`, `AZURE_TRUSTED_SIGNING_ENDPOINT`,
      `AZURE_CODE_SIGNING_ACCOUNT`, `AZURE_CERT_PROFILE`,
      `AZURE_PUBLISHER_NAME`.
    - A code-signing certificate: `WIN_CSC_LINK` (base64 `.pfx`) and
      `WIN_CSC_KEY_PASSWORD`.
  - macOS: `CSC_LINK` (base64 Developer ID Application `.p12`),
    `CSC_KEY_PASSWORD`, `APPLE_ID`, `APPLE_APP_SPECIFIC_PASSWORD`,
    `APPLE_TEAM_ID`.
- **arm64 runners.** `windows-11-arm` and `ubuntu-24.04-arm` must be
  available to this repository (free for public repositories; a private
  repository needs them enabled for its plan). Otherwise switch those
  matrix entries to cross-compiling on x64 runners. These legs were not
  run before the first release (Windows arm64 needs `clang-cl` for
  `aws-lc-sys`, which the workflow sets); the dry run is their first test.
- **Actions minutes** for macOS and the three-OS matrices.
- **Repository naming** (plan §12): keep `relay-rewrite` or rename to
  `relay`. A rename changes the URLs in `electron-builder.config.cjs`
  (`publish`), `Cargo.toml` (`repository`), `package.json` (`homepage`),
  `CHANGELOG.md` and `README.md`; the desktop updater follows GitHub's
  redirect, but update them before the first release.
- **Cut-over of the reference** (plan R9): a final README pointer in
  `utkuvibing/relay` to this repository, then archive it. Only after
  `v0.2.0` is published.

## Not in this release

- The installer's offer to put `relay` on `PATH` (needs an
  install/uninstall cycle on clean machines first).
- Homebrew formula, winget manifest, shell/PowerShell install scripts and
  a static `x86_64-unknown-linux-musl` build (plan §7). The CLI ships as
  archives with checksums; the plan's `cargo-dist` is replaced by
  `cargo xtask dist-cli`, which every runner and every developer machine
  can run without another tool.
