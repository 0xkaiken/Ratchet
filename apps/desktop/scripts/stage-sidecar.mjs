// Stage the ratchet binaries the installers ship: resources/bin/<arch>/ratchet[.exe],
// which electron-builder packs as resources/bin/ratchet[.exe] for that arch
// (electron-builder.config.cjs builds exactly the archs staged here).
//
// * RATCHET_BIN_X64 / RATCHET_BIN_ARM64 name one binary per arch (the release
//   pipeline passes signed ones).
// * RATCHET_BIN names the binary for this machine's arch. On macOS it must be
//   a universal (lipo) binary and is staged for both archs of the
//   universal app.
// * Otherwise the workspace's release build, for this machine's arch.

import { chmodSync, copyFileSync, existsSync, mkdirSync, rmSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const app = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const exe = process.platform === 'win32' ? 'ratchet.exe' : 'ratchet'
const ARCHS = ['x64', 'arm64']

const sources = {}
for (const arch of ARCHS) {
  const named = process.env[`RATCHET_BIN_${arch.toUpperCase()}`]
  if (named) sources[arch] = named
}
if (Object.keys(sources).length === 0) {
  const source = process.env.RATCHET_BIN ?? resolve(app, '..', '..', 'target', 'release', exe)
  if (process.platform === 'darwin') for (const arch of ARCHS) sources[arch] = source
  else sources[process.arch] = source
}

const bin = join(app, 'resources', 'bin')
rmSync(bin, { recursive: true, force: true })
for (const [arch, source] of Object.entries(sources)) {
  if (!ARCHS.includes(arch)) {
    console.error(`stage-sidecar: no installer for arch ${arch}`)
    process.exit(1)
  }
  if (!existsSync(source)) {
    console.error(
      `stage-sidecar: ${source} does not exist; run \`cargo build --release -p ratchet-cli\` or set RATCHET_BIN`,
    )
    process.exit(1)
  }
  const target = join(bin, arch, exe)
  mkdirSync(dirname(target), { recursive: true })
  copyFileSync(source, target)
  if (process.platform !== 'win32') chmodSync(target, 0o755)
  console.log(`stage-sidecar: ${source} -> ${target}`)
}
