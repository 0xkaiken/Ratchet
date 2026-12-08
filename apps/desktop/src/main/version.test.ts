// The desktop app and the ratchet binary it bundles release as one version
// (plan §10: the tag must match Cargo.toml and package.json).

import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'

import { expect, it } from 'vitest'

it('package.json matches the Cargo workspace version', () => {
  const pkg = JSON.parse(readFileSync(resolve(__dirname, '../../package.json'), 'utf8')) as { version: string }
  const cargo = readFileSync(resolve(__dirname, '../../../../Cargo.toml'), 'utf8')
  const workspace = cargo.slice(cargo.indexOf('[workspace.package]'))
  const version = /^version\s*=\s*"([^"]+)"/m.exec(workspace)?.[1]
  expect(version).toBeDefined()
  expect(pkg.version).toBe(version)
})
