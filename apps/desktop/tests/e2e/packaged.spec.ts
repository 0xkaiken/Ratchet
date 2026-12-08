// Packaged smoke test (plan §10): the built app finds its bundled sidecar
// in resources/bin and reaches `ready`. Runs when RATCHET_PACKAGED_APP names
// the packaged executable (`npm run dist:dir` output); skipped otherwise.

/// <reference lib="dom" />

import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'

import { type ElectronApplication, _electron as electron, expect, test } from '@playwright/test'

const executable = process.env.RATCHET_PACKAGED_APP

/** resources/bin next to the packaged executable, per platform layout. */
function bundledRatchet(app: string): string {
  const exe = process.platform === 'win32' ? 'ratchet.exe' : 'ratchet'
  const resources =
    process.platform === 'darwin' ? resolve(dirname(app), '..', 'Resources') : join(dirname(app), 'resources')
  return join(resources, 'bin', exe)
}

test.skip(!executable, 'set RATCHET_PACKAGED_APP to the packaged executable')

let root: string
let running: ElectronApplication | null = null

test.afterEach(async () => {
  await running?.close().catch(() => undefined)
  running = null
  rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 })
})

test('the packaged app drives its bundled sidecar', async () => {
  const app = executable as string
  const ratchet = bundledRatchet(app)
  expect(existsSync(ratchet), ratchet).toBe(true)
  const version = (JSON.parse(readFileSync(resolve(__dirname, '../../package.json'), 'utf8')) as { version: string })
    .version
  expect(execFileSync(ratchet, ['--version']).toString().trim()).toBe(`ratchet ${version}`)

  root = mkdtempSync(join(tmpdir(), 'ratchet-packaged-'))
  const workspace = join(root, 'demo')
  mkdirSync(workspace)
  execFileSync(ratchet, ['init'], { cwd: workspace })

  const env: Record<string, string> = { ...(process.env as Record<string, string>) }
  delete env.RATCHET_BIN
  running = await electron.launch({
    executablePath: app,
    env: { ...env, RATCHET_DESKTOP_USER_DATA: join(root, 'profile'), RATCHET_DESKTOP_OPEN: workspace },
  })
  const page = await running.firstWindow()
  await page.getByTestId('open-workspace').filter({ hasText: 'demo' }).click()
  await expect(page.getByTestId('sidecar-state')).toHaveAttribute('data-state', 'ready')
  await expect(page.getByTestId('workspace-name')).toHaveText('demo')
  const info = await page.evaluate(async () => {
    const [workspace] = ((await window.ratchet.listWorkspaces()) as { ok: true; data: { key: string }[] }).data
    return window.ratchet.sidecarInfo({ workspace: workspace?.key ?? '' })
  })
  expect(info).toMatchObject({ ok: true, data: { version, schemaVersion: 9 } })
})
