// Desktop E2E (plan §9 R8, §11): the built app against the real `ratchet`
// binary in a scratch workspace and profile.

/// <reference lib="dom" />

import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

import { type ElectronApplication, _electron as electron, expect, test } from '@playwright/test'

const binary =
  process.env.RATCHET_BIN ??
  resolve(__dirname, '../../../../target/debug', process.platform === 'win32' ? 'ratchet.exe' : 'ratchet')

let root: string
let workspace: string
let running: ElectronApplication | null = null

test.beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), 'ratchet-desktop-e2e-'))
  workspace = join(root, 'demo')
  mkdirSync(workspace)
  execFileSync(binary, ['init'], { cwd: workspace })
})

test.afterEach(async () => {
  await running?.close().catch(() => undefined)
  running = null
  rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 })
})

async function launch(): Promise<ElectronApplication> {
  running = await electron.launch({
    args: [resolve(__dirname, '../..')],
    env: {
      ...process.env,
      RATCHET_BIN: binary,
      RATCHET_DESKTOP_USER_DATA: join(root, 'profile'),
      RATCHET_DESKTOP_OPEN: workspace,
      RATCHET_DESKTOP_TEST: '1',
    },
  })
  return running
}

function alive(pid: number): boolean {
  try {
    process.kill(pid, 0)
    return true
  } catch {
    return false
  }
}

test('opens a workspace through its sidecar, with an isolated renderer', async () => {
  const app = await launch()
  const page = await app.firstWindow()
  await page.getByTestId('open-workspace').filter({ hasText: 'demo' }).click()
  await expect(page.getByTestId('sidecar-state')).toHaveAttribute('data-state', 'ready')
  await expect(page.getByTestId('workspace-name')).toHaveText('demo')

  // The renderer has no Node, no Electron, and one frozen bridge.
  const renderer = await page.evaluate(() => ({
    process: typeof (globalThis as { process?: unknown }).process,
    require: typeof (globalThis as { require?: unknown }).require,
    frozen: Object.isFrozen(window.ratchet),
    origin: location.origin,
  }))
  expect(renderer).toEqual({ process: 'undefined', require: 'undefined', frozen: true, origin: 'app://ratchet' })

  // Nothing reaches the sidecar unvalidated.
  const refused = await page.evaluate(() => window.ratchet.status({ workspace: 'not-a-key' } as never))
  expect(refused).toMatchObject({ ok: false, code: 'invalid_input' })

  await app.close()
})

test('a killed main process leaves no sidecar behind', async () => {
  const app = await launch()
  const page = await app.firstWindow()
  await page.getByTestId('open-workspace').filter({ hasText: 'demo' }).click()
  await expect(page.getByTestId('sidecar-state')).toHaveAttribute('data-state', 'ready')
  const pids = await app.evaluate(() =>
    (globalThis as unknown as { __ratchetTest: { sidecarPids: () => number[] } }).__ratchetTest.sidecarPids(),
  )
  expect(pids).toHaveLength(1)
  const [sidecar] = pids as [number]
  expect(alive(sidecar)).toBe(true)

  // SIGKILL / TerminateProcess of the main process itself (on Windows
  // `app.process()` is a launcher): no quit handler runs, stdin EOF must.
  const main = await app.evaluate(() => process.pid)
  process.kill(main, 'SIGKILL')
  running = null
  await expect.poll(() => alive(sidecar), { timeout: 30_000 }).toBe(false)
})
