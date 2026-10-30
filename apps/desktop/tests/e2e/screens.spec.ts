// Desktop E2E for the R8.5 screens: real sidecar, fake agents. A build
// through the UI parks at approval_required and a deliberate approval
// closes it; an API agent answers Ask and a Room seat.

/// <reference lib="dom" />

import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { type Server, createServer } from 'node:http'
import type { AddressInfo } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

import { type ElectronApplication, type Page, _electron as electron, expect, test } from '@playwright/test'

const debug = resolve(__dirname, '../../../../target/debug')
const exe = (name: string) => join(debug, process.platform === 'win32' ? `${name}.exe` : name)
const binary = process.env.RELAY_BIN ?? exe('relay')
const fakeHarness = exe('fake-harness')
const yaml = (path: string) => `'${path.replaceAll('\\', '/')}'`
/** Screenshots of each screen, kept with the test results for review. */
const shot = (page: Page, name: string) => page.screenshot({ path: join('test-results', 'screens', `${name}.png`) })

let root: string
let running: ElectronApplication | null = null
let fake: Server | null = null

test.beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), 'relay-desktop-screens-'))
})

test.afterEach(async () => {
  await running?.close().catch(() => undefined)
  running = null
  fake?.close()
  fake = null
  rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 })
})

function workspace(files: Record<string, string>, git = false): string {
  const dir = join(root, 'demo')
  mkdirSync(dir)
  for (const [name, content] of Object.entries(files)) {
    mkdirSync(join(dir, name, '..'), { recursive: true })
    writeFileSync(join(dir, name), content)
  }
  if (git) {
    const g = (...args: string[]) => execFileSync('git', args, { cwd: dir })
    g('init', '-q')
    g('-c', 'user.name=e2e', '-c', 'user.email=e2e@example.invalid', 'add', '-A')
    g('-c', 'user.name=e2e', '-c', 'user.email=e2e@example.invalid', 'commit', '-q', '-m', 'initial')
  }
  execFileSync(binary, ['init'], { cwd: dir })
  return dir
}

/** An OpenAI-compatible endpoint answering with `replies`, in order. */
async function fakeOpenAi(replies: string[]): Promise<string> {
  const queue = [...replies]
  fake = createServer((req, res) => {
    req.resume()
    req.on('end', () => {
      const content = queue.shift() ?? 'out of replies'
      res.writeHead(200, { 'content-type': 'application/json' })
      res.end(
        JSON.stringify({
          id: 'chatcmpl-e2e',
          object: 'chat.completion',
          choices: [{ index: 0, message: { role: 'assistant', content }, finish_reason: 'stop' }],
          usage: { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 },
        }),
      )
    })
  })
  await new Promise<void>((done) => fake?.listen(0, '127.0.0.1', done))
  return `http://127.0.0.1:${(fake.address() as AddressInfo).port}/v1`
}

async function open(dir: string): Promise<Page> {
  running = await electron.launch({
    args: [resolve(__dirname, '../..')],
    env: {
      ...process.env,
      RELAY_BIN: binary,
      RELAY_DESKTOP_USER_DATA: join(root, 'profile'),
      RELAY_DESKTOP_OPEN: dir,
      OPENAI_API_KEY: 'sk-e2e-test-key',
    },
  })
  const page = await running.firstWindow()
  await page.getByTestId('open-workspace').filter({ hasText: 'demo' }).click()
  await expect(page.getByTestId('sidecar-state')).toHaveAttribute('data-state', 'ready')
  return page
}

const codexStep = (text: string, files?: Record<string, string>) => ({
  stdout: [
    JSON.stringify({ type: 'thread.started', thread_id: 'e2e-thread' }),
    JSON.stringify({ type: 'item.completed', item: { id: 'item_1', type: 'agent_message', text } }),
    JSON.stringify({ type: 'turn.completed', usage: { input_tokens: 10, output_tokens: 5 } }),
  ],
  ...(files ? { write_files: files } : {}),
})

test('a build parks for approval and a deliberate approval closes it', async () => {
  const script = join(root, 'script.json')
  writeFileSync(
    script,
    JSON.stringify({
      steps: [
        codexStep('## Goal\nGreet.\n## Steps\n1. Write hello.txt\n## Files\nhello.txt\n## Verification\nhello.txt contains hello'),
        codexStep('wrote hello.txt', { 'hello.txt': 'hello world\n' }),
        codexStep(JSON.stringify({ schema_version: 'relay.review.v1', verdict: 'pass', summary: 'Looks right.', findings: [] })),
      ],
    }),
  )
  const dir = workspace(
    {
      '.gitignore': '.relay/\n',
      'README.md': '# demo\n',
      'relay.yaml': [
        'agents:',
        '  codex:',
        '    backend: harness',
        '    adapter: codex_cli',
        '    harness:',
        `      executable_path: ${yaml(fakeHarness)}`,
        `      extra_args: ['--fake-script', ${yaml(script)}]`,
        '      grant: workspace_write',
        '      timeout_seconds: 30',
        '  api:',
        '    backend: api',
        '    adapter: openai_compatible',
        '    model: e2e-model',
        '    base_url: http://127.0.0.1:9/v1',
        'roles:',
        '  planner: api',
        '  implementer: codex',
        'verification:',
        `  program: ${yaml(fakeHarness)}`,
        "  args: ['--fake-check', 'hello.txt', 'hello']",
        '  timeout_seconds: 30',
        '',
      ].join('\n'),
    },
    true,
  )
  const page = await open(dir)

  await page.getByRole('button', { name: 'Build' }).click()
  const build = page.getByRole('dialog', { name: 'Build' })
  await build.locator('textarea[name="prompt"]').fill('Create hello.txt')
  await build.locator('select[name="agent"]').selectOption('codex')
  await build.getByRole('button', { name: 'Build' }).click()

  // The dialog navigates to the task once the operation settles.
  await expect(page.locator('h1')).toHaveText('Create hello.txt', { timeout: 60_000 })
  await expect(page.locator('header [data-state="approval_required"]')).toBeVisible()
  await shot(page, 'task-approval-required')
  await page.getByRole('link', { name: /Approvals/ }).click()
  await page.getByRole('button', { name: 'Approve…' }).click()

  const approve = page.getByRole('dialog', { name: 'Approve task' })
  const confirm = approve.getByRole('button', { name: /Approve as human:/ })
  await expect(confirm).toBeDisabled()
  await approve.locator('input[name="identity"]').fill('utku sahin')
  await expect(confirm).toBeDisabled()
  await approve.locator('input[name="identity"]').fill('utku')
  await expect(confirm).toHaveText('Approve as human:utku')
  await confirm.click()

  await expect(page.getByText('Nothing is waiting for approval.')).toBeVisible()
  await page.getByRole('link', { name: 'Tasks' }).click()
  await expect(page.locator('[data-state="done"]')).toBeVisible()
  await page.getByRole('link', { name: 'Overview' }).click()
  await shot(page, 'overview')
})

test('an agent answers Ask and a Room seat answers in the feed', async () => {
  const baseUrl = await fakeOpenAi(['Hello from the planner.', 'Start with the read path.'])
  const agent = (name: string) =>
    [`  ${name}:`, '    backend: api', '    adapter: openai_compatible', '    model: e2e-model', `    base_url: ${baseUrl}`]
  const dir = workspace({
    'relay.yaml': ['agents:', ...agent('pl'), ...agent('codex'), 'roles:', '  planner: pl', '  implementer: codex', ''].join(
      '\n',
    ),
  })
  const page = await open(dir)

  // The Agents screen states whether each key is configured, never the key.
  await page.getByRole('link', { name: 'Agents' }).click()
  const pl = page.getByRole('row', { name: /^pl / })
  await expect(pl).toContainText('e2e-model')
  await expect(pl.locator('[data-state="configured"]')).toBeVisible()
  await expect(page.locator('body')).not.toContainText('sk-e2e-test-key')
  await shot(page, 'agents')

  await page.getByRole('button', { name: 'Ask' }).first().click()
  const ask = page.getByRole('dialog', { name: 'Ask an agent' })
  await ask.locator('select[name="agent"]').selectOption('pl')
  await ask.locator('textarea[name="prompt"]').fill('Say hello.')
  await ask.getByRole('button', { name: 'Ask', exact: true }).click()
  await expect(ask.getByTestId('ask-result')).toContainText('Hello from the planner.')
  await ask.getByRole('button', { name: 'Close' }).click()

  await page.getByRole('button', { name: 'Room' }).click()
  const room = page.getByRole('dialog', { name: 'New Room' })
  await room.locator('input[name="name"]').fill('Design')
  await room.getByRole('button', { name: 'Create' }).click()
  await expect(page.locator('h1')).toHaveText('Design')

  await page.locator('select[name="seat"]').selectOption('planner')
  await page.locator('textarea[name="question"]').fill('Where do we start?')
  await page.locator('input[name="identity"]').fill('utku')
  await page.getByRole('button', { name: 'Ask', exact: true }).last().click()
  await expect(page.getByTestId('room-feed')).toContainText('Start with the read path.', { timeout: 60_000 })
  await expect(page.getByTestId('room-feed')).toContainText('human:utku')
  await shot(page, 'room')
})
