// Stage the relay binary the installer ships (resources/bin/relay[.exe]).
// RELAY_BIN names it; otherwise the workspace's release build. CI passes a
// signed binary (and a universal one on macOS).

import { chmodSync, copyFileSync, existsSync, mkdirSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const app = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const exe = process.platform === 'win32' ? 'relay.exe' : 'relay'
const source = process.env.RELAY_BIN ?? resolve(app, '..', '..', 'target', 'release', exe)

if (!existsSync(source)) {
  console.error(`stage-sidecar: ${source} does not exist; run \`cargo build --release -p relay-cli\` or set RELAY_BIN`)
  process.exit(1)
}
const target = join(app, 'resources', 'bin', exe)
mkdirSync(dirname(target), { recursive: true })
copyFileSync(source, target)
if (process.platform !== 'win32') chmodSync(target, 0o755)
console.log(`stage-sidecar: ${source} -> ${target}`)
