// Desktop E2E for the R8.5 screens: real sidecar, fake agents. A build
// through the UI parks at approval_required and a deliberate approval
// closes it; an API agent answers Ask and a Room seat.

/// <reference lib="dom" />

import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { type Server, createServer } from 'node:http'
import type { AddressInfo } from 'node:net'
import { tmpdir } from 'node:os'
import { delimiter, join, resolve } from 'node:path'

import { type ElectronApplication, type Page, _electron as electron, expect, test } from '@playwright/test'

const debug = resolve(__dirname, '../../../../target/debug')
const exe = (name: string) => join(debug, process.platform === 'win32' ? `${name}.exe` : name)
const binary = process.env.RATCHET_BIN ?? exe('ratchet')
const fakeRunner = exe('fake-runner')
const yaml = (path: string) => `'${path.replaceAll('\\', '/')}'`
/** Screenshots of each screen, kept with the test results for review. */
const shot = (page: Page, name: string) =>
  page.screenshot({ path: join('test-results', 'screens', `${name}.png`), animations: 'disabled' })

let root: string
let running: ElectronApplication | null = null
let fake: Server | null = null

test.beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), 'ratchet-desktop-screens-'))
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
async function fakeOpenAi(replies: (string | ((model: string) => string))[], models: string[] = []): Promise<string> {
  const queue = [...replies]
  fake = createServer((req, res) => {
    if (req.method === 'GET' && req.url === '/v1/models') {
      res.writeHead(200, { 'content-type': 'application/json' })
      res.end(JSON.stringify({ data: models.map((id) => ({ id })) }))
      return
    }
    let body = ''
    req.setEncoding('utf8').on('data', (chunk: string) => { body += chunk })
    req.on('end', () => {
      const reply = queue.shift() ?? 'out of replies'
      const content = typeof reply === 'function' ? reply(JSON.parse(body).model) : reply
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

async function open(dir: string, baseUrl?: string, env?: Record<string, string>): Promise<Page> {
  running = await electron.launch({
    args: [resolve(__dirname, '../..')],
    env: {
      ...process.env,
      RATCHET_BIN: binary,
      RATCHET_DESKTOP_USER_DATA: join(root, 'profile'),
      RATCHET_DESKTOP_OPEN: dir,
      OPENAI_API_KEY: 'sk-e2e-test-key',
      ...(baseUrl ? { OPENAI_BASE_URL: baseUrl } : {}),
      ...env,
    },
  })
  const page = await running.firstWindow()
  await expect(page.getByTestId('open-workspace').filter({ hasText: 'demo' })).toBeVisible()
  await shot(page, 'picker')
  await page.getByTestId('open-workspace').filter({ hasText: 'demo' }).click()
  await expect(page.getByTestId('sidecar-state')).toHaveAttribute('data-state', 'ready')
  return page
}

/** Start work from the sidebar's New menu. */
async function startNew(page: Page, item: RegExp): Promise<void> {
  await page.getByRole('button', { name: 'New', exact: true }).click()
  await expect(page.getByRole('menuitem', { name: item })).toBeVisible()
  await shot(page, 'new-menu')
  await page.getByRole('menuitem', { name: item }).click()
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
        codexStep(JSON.stringify({ schema_version: 'ratchet.review.v1', verdict: 'pass', summary: 'Looks right.', findings: [] })),
      ],
    }),
  )
  const dir = workspace(
    {
      '.gitignore': '.ratchet/\n',
      'README.md': '# demo\n',
      'ratchet.yaml': [
        'agents:',
        '  codex:',
        '    backend: runner',
        '    adapter: codex_cli',
        '    runner:',
        `      executable_path: ${yaml(fakeRunner)}`,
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
        `  program: ${yaml(fakeRunner)}`,
        "  args: ['--fake-check', 'hello.txt', 'hello']",
        '  timeout_seconds: 30',
        '',
      ].join('\n'),
    },
    true,
  )
  const page = await open(dir)

  await startNew(page, /^Build/)
  const build = page.getByRole('dialog', { name: 'Build' })
  await build.locator('textarea[name="prompt"]').fill('Create hello.txt')
  await build.locator('select[name="agent"]').selectOption('codex')
  await shot(page, 'build-dialog')
  await build.getByRole('button', { name: 'Build' }).click()

  // The dialog navigates to the task once the operation settles.
  await expect(page.locator('h1')).toHaveText('Create hello.txt', { timeout: 60_000 })
  await expect(page.locator('header [data-state="approval_required"]')).toBeVisible()
  await shot(page, 'task-approval-required')
  await page.getByRole('link', { name: /Approvals/ }).click()
  await expect(page.getByRole('button', { name: 'Approve…' })).toBeVisible()
  await shot(page, 'approvals')
  await page.getByRole('button', { name: 'Approve…' }).click()

  const approve = page.getByRole('dialog', { name: 'Approve task' })
  const confirm = approve.getByRole('button', { name: /Approve as human:/ })
  await expect(confirm).toBeDisabled()
  await approve.locator('input[name="identity"]').fill('utku sahin')
  await expect(confirm).toBeDisabled()
  await approve.locator('input[name="identity"]').fill('utku')
  await expect(confirm).toHaveText('Approve as human:utku')
  await shot(page, 'approve-dialog')
  await confirm.click()

  await expect(page.getByText('Nothing is waiting for approval.')).toBeVisible()
  await page.getByRole('link', { name: 'Tasks' }).click()
  await expect(page.locator('[data-state="done"]')).toBeVisible()
  await shot(page, 'tasks')
  await page.getByRole('link', { name: 'Overview' }).click()
  await expect(page.getByTestId('workspace-name')).toHaveText('demo')
  await shot(page, 'overview')
})

test('your name is set once from the title bar', async () => {
  const page = await open(
    workspace({
      'ratchet.yaml': ['agents:', '  gpt: { backend: api, adapter: openai, model: m }', 'roles:', '  planner: gpt', ''].join(
        '\n',
      ),
    }),
  )
  await expect(page.getByTestId('profile')).toHaveText('Set your name')
  await page.getByTestId('profile').click()
  const profile = page.getByRole('dialog', { name: 'Your name' })
  await profile.locator('input[name="profile-name"]').fill('utku sahin')
  await expect(profile.getByRole('button', { name: 'Save name' })).toBeDisabled()
  await profile.locator('input[name="profile-name"]').fill('utku')
  await shot(page, 'profile-dialog')
  await profile.getByRole('button', { name: 'Save name' }).click()
  await expect(page.getByTestId('profile')).toHaveText('human:utku')

  // Every place that records a name starts from it.
  await startNew(page, /^New Room/)
  const room = page.getByRole('dialog', { name: 'New Room' })
  await room.locator('input[name="name"]').fill('Named')
  await room.getByRole('button', { name: 'Create' }).click()
  await expect(page.locator('input[name="identity"]')).toHaveValue('utku')
})

test('the saved theme is applied and survives a reload', async () => {
  const page = await open(workspace({}))
  await expect(page.locator('html')).not.toHaveClass(/dark/)
  await shot(page, 'overview-empty')

  await page.getByRole('link', { name: 'Settings' }).click()
  await page.getByRole('button', { name: 'Dark' }).click()
  await page.getByRole('button', { name: 'Save changes' }).click()
  await expect(page.locator('html')).toHaveClass(/dark/)
  await shot(page, 'settings-dark')

  // A reload stays on the same screen and reads the theme back from settings.
  await page.reload()
  await expect(page.getByRole('button', { name: 'Dark' })).toHaveAttribute('aria-pressed', 'true')
  await expect(page.locator('html')).toHaveClass(/dark/)
  await page.getByRole('link', { name: 'Overview' }).click()
  await expect(page.getByTestId('workspace-name')).toHaveText('demo')
  await shot(page, 'overview-empty-dark')
})

test('a coding agent found on this computer is added, given a role and removed', async () => {
  const bin = join(root, 'bin')
  mkdirSync(bin)
  copyFileSync(fakeRunner, join(bin, process.platform === 'win32' ? 'codex.exe' : 'codex'))
  // `ratchet init` writes the default ratchet.yaml: one API agent, no coding agent.
  const dir = workspace({})
  const config = () => readFileSync(join(dir, 'ratchet.yaml'), 'utf8')
  const page = await open(dir, undefined, { PATH: `${bin}${delimiter}${process.env.PATH}` })

  // With no role bound, a Room has no seats: the dialog says where to fix that.
  await startNew(page, /^New Room/)
  const unseated = page.getByRole('dialog', { name: 'New Room' })
  await unseated.locator('input[name="name"]').fill('Too early')
  await expect(unseated.getByRole('button', { name: 'Create' })).toBeDisabled()
  await unseated.getByRole('link', { name: 'Give a role to an agent' }).click()

  await expect(page.getByRole('row', { name: /^gpt / })).toBeVisible()
  await page.getByRole('button', { name: 'Add Codex' }).click()
  const add = page.getByRole('dialog', { name: 'Add Codex' })
  await expect(add.locator('input[name="agent-name"]')).toHaveValue('codex')
  await shot(page, 'add-agent-dialog')
  await add.getByRole('button', { name: 'Add agent' }).click()

  const codex = page.getByRole('row', { name: /^codex / })
  await expect(codex).toContainText('codex_cli')
  await expect(page.getByText('In this workspace as codex')).toBeVisible()
  await page.getByRole('combobox', { name: 'Agent for Implementer' }).selectOption('codex')
  await expect(codex).toContainText('Implementer')
  await expect(codex.getByRole('button', { name: 'Remove codex' })).toBeDisabled()
  await shot(page, 'agents-setup')

  // Written to ratchet.yaml, with the rest of the file kept.
  expect(config()).toContain('# API keys come from the environment; never put them in this file.')
  expect(config()).toContain(['    adapter: codex_cli', '    runner:', '      grant: workspace_write'].join('\n'))
  expect(config()).toContain(['roles:', '  implementer: codex'].join('\n'))

  // The engine reads the new file: a new Room seats the implementer.
  await startNew(page, /^New Room/)
  const room = page.getByRole('dialog', { name: 'New Room' })
  await room.locator('input[name="name"]').fill('Setup')
  await room.getByRole('button', { name: 'Create' }).click()
  await expect(page.locator('select[name="seat"]')).toHaveValue('implementer')

  await page.getByRole('link', { name: 'Agents' }).click()
  await page.getByRole('combobox', { name: 'Agent for Implementer' }).selectOption('')
  await codex.getByRole('button', { name: 'Remove codex' }).click()
  await expect(codex).toHaveCount(0)
  expect(config()).not.toContain('roles:')
  expect(config()).not.toContain('    adapter: codex_cli')
})

test('a discussion says which roles it still needs, and the engine\'s refusal is shown', async () => {
  const dir = workspace({
    'ratchet.yaml': ['agents:', '  gpt: { backend: api, adapter: openai, model: m }', 'roles:', '  planner: gpt', ''].join(
      '\n',
    ),
    'protocols/debate.yaml': readFileSync(resolve(__dirname, '../../../../protocols/debate.yaml'), 'utf8'),
  })
  const page = await open(dir)
  await startNew(page, /^Start a discussion/)
  const dialog = page.getByRole('dialog', { name: 'Start a discussion' })
  const start = dialog.getByRole('button', { name: 'Start', exact: true })
  await dialog.locator('textarea[name="topic"]').fill('SolidWorks modeling')
  await expect(dialog).toContainText('Still empty: Architect, Critic, Repository expert, Moderator.')
  await expect(start).toBeDisabled()
  await shot(page, 'discussion-needs-roles')

  // A protocol file names its own roles, so the engine decides: its reason is shown.
  await dialog.getByText('Options').click()
  await dialog.locator('input[name="protocol"]').fill('protocols/debate.yaml')
  await start.click()
  await expect(dialog.getByRole('alert')).toContainText('architect, critic, repository_expert, moderator')

  // The roles are filled on the Agents screen; then the debate can start.
  await dialog.locator('input[name="protocol"]').fill('')
  await dialog.getByRole('link', { name: 'Give these roles to agents' }).click()
  for (const role of ['Architect', 'Critic', 'Repository expert', 'Moderator']) {
    await page.getByRole('combobox', { name: `Agent for ${role}` }).selectOption('gpt')
    await expect(page.getByRole('combobox', { name: `Agent for ${role}` })).toHaveValue('gpt')
  }
  await expect(page.getByText('All of them have an agent.')).toBeVisible()
  await startNew(page, /^Start a discussion/)
  await expect(dialog).not.toContainText('Still empty')
  await expect(start).toBeEnabled()
})

test('Settings keeps the selected MCP servers for each agent', async () => {
  const registry = join(root, 'registry')
  mkdirSync(registry)
  copyFileSync(fakeRunner, join(registry, process.platform === 'win32' ? 'codex.exe' : 'codex'))
  writeFileSync(join(registry, 'ratchet-test-mcp.json'), JSON.stringify([
    { name: 'solidworks', enabled: true },
    { name: 'other', enabled: true },
    { name: 'codex_app', enabled: false },
  ]))
  writeFileSync(join(registry, '.claude.json'), JSON.stringify({
    mcpServers: { 'claude-solidworks': { command: 'fake' } },
  }))
  const script = join(root, 'script.json')
  const record = join(root, 'record.json')
  writeFileSync(script, JSON.stringify({ ...codexStep('Checked MCP selection.'), record }))
  const dir = workspace({
    'ratchet.yaml': [
      'agents:',
      '  codex:',
      '    backend: runner',
      '    adapter: codex_cli',
      '    runner:',
      '      grant: workspace_write',
      `      extra_args: ['--fake-script', ${yaml(script)}]`,
      '  claude: { backend: runner, adapter: claude_code }',
      'roles:',
      '  planner: codex',
      '',
    ].join('\n'),
  })
  const env = {
    CODEX_HOME: registry,
    CLAUDE_CONFIG_DIR: registry,
    PATH: `${registry}${delimiter}${process.env.PATH}`,
  }
  const page = await open(dir, undefined, env)
  await page.getByRole('link', { name: 'Settings' }).click()
  const settings = page.getByRole('region', { name: 'MCP Servers' })
  await settings.getByRole('combobox', { name: 'MCP agent' }).selectOption('claude')
  await expect(settings.getByRole('checkbox', { name: 'claude-solidworks' })).toBeVisible()
  await settings.getByRole('combobox', { name: 'MCP agent' }).selectOption('codex')
  await settings.getByRole('checkbox', { name: 'solidworks' }).check()
  await settings.getByRole('button', { name: 'Save MCP servers' }).click()
  await expect(settings.getByText('Saved', { exact: true })).toBeVisible()

  await running?.close()
  const reopened = await open(dir, undefined, env)
  await reopened.getByRole('link', { name: 'Settings' }).click()
  const saved = reopened.getByRole('region', { name: 'MCP Servers' })
  await saved.getByRole('combobox', { name: 'MCP agent' }).selectOption('codex')
  await expect(saved.getByRole('checkbox', { name: 'solidworks' })).toBeChecked()
  await expect(saved.getByRole('checkbox', { name: 'other' })).not.toBeChecked()
  await startNew(reopened, /^Ask an agent/)
  const ask = reopened.getByRole('dialog', { name: 'Ask an agent' })
  await ask.locator('select[name="agent"]').selectOption('codex')
  await ask.locator('textarea[name="prompt"]').fill('Check MCP selection.')
  await ask.getByRole('button', { name: 'Ask', exact: true }).click()
  await expect(ask.getByTestId('ask-result')).toContainText('Checked MCP selection.')
  const { argv } = JSON.parse(readFileSync(record, 'utf8')) as { argv: string[] }
  expect(argv).toContain('mcp_servers.other.enabled=false')
  expect(argv).not.toContain('mcp_servers.solidworks.enabled=false')
  expect(argv).not.toContain('mcp_servers.codex_app.enabled=false')

  await ask.getByRole('button', { name: 'Close' }).click()
  await startNew(reopened, /^New Room/)
  const room = reopened.getByRole('dialog', { name: 'New Room' })
  await room.locator('input[name="name"]').fill('MCP check')
  await room.getByRole('button', { name: 'Create' }).click()
  await reopened.locator('textarea[name="question"]').fill('Check the read-only grant.')
  await reopened.locator('input[name="identity"]').fill('utku')
  await reopened.getByRole('button', { name: 'Ask', exact: true }).click()
  await expect(reopened.getByTestId('room-feed')).toContainText('Checked MCP selection.')
  const readOnly = JSON.parse(readFileSync(record, 'utf8')) as { argv: string[] }
  expect(readOnly.argv).toContain('read-only')
  expect(readOnly.argv).toContain('mcp_servers.solidworks.enabled=false')
})

test('an agent answers Ask and a Room seat answers in the feed', async () => {
  const baseUrl = await fakeOpenAi([
    'Hello from the planner.',
    (model) => `Workspace default: **${model}**\n\n- first\n- second`,
    (model) => `Message override: ${model}`,
    (model) => `Persisted seat: ${model}`,
  ], ['workspace-model', 'message-model', 'seat-model'])
  const agent = (name: string) =>
    [`  ${name}:`, '    backend: api', '    adapter: openai_compatible', '    model: e2e-model', `    base_url: ${baseUrl}`]
  const dir = workspace({
    'ratchet.yaml': ['agents:', ...agent('pl'), ...agent('codex'), 'roles:', '  planner: pl', '  implementer: codex', ''].join(
      '\n',
    ),
  })
  const page = await open(dir, baseUrl)

  // The Agents screen states whether each key is configured, never the key.
  await page.getByRole('link', { name: 'Agents' }).click()
  const pl = page.getByRole('row', { name: /^pl / })
  await expect(pl).toContainText('e2e-model')
  await expect(pl.locator('[data-state="configured"]')).toBeVisible()
  await expect(page.locator('body')).not.toContainText('sk-e2e-test-key')
  await shot(page, 'agents')

  await startNew(page, /^Ask an agent/)
  const ask = page.getByRole('dialog', { name: 'Ask an agent' })
  await ask.locator('select[name="agent"]').selectOption('pl')
  await ask.locator('textarea[name="prompt"]').fill('Say hello.')
  await ask.getByRole('button', { name: 'Ask', exact: true }).click()
  await expect(ask.getByTestId('ask-result')).toContainText('Hello from the planner.')
  await ask.getByRole('button', { name: 'Close' }).click()

  await page.getByRole('link', { name: 'Settings' }).click()
  await page.getByRole('combobox', { name: 'Default model for pl' }).selectOption('workspace-model')
  await page.getByRole('button', { name: 'Save changes' }).click()
  await expect(page.getByText('Saved', { exact: true })).toBeVisible()

  await startNew(page, /^New Room/)
  const room = page.getByRole('dialog', { name: 'New Room' })
  await room.locator('input[name="name"]').fill('Design')
  await room.getByRole('button', { name: 'Create' }).click()
  await expect(page.locator('h1')).toHaveText('Design')

  const send = async (roomPage: Page, prompt: string) => {
    await roomPage.locator('textarea[name="question"]').fill(prompt)
    await roomPage.locator('input[name="identity"]').fill('utku')
    await roomPage.getByRole('button', { name: 'Ask', exact: true }).click()
  }
  await expect(page.locator('select[name="seat"]')).toHaveValue('planner')
  await expect(page.getByPlaceholder('Describe what you want to do and any constraints.')).toBeVisible()
  await send(page, 'Where do we start?')
  await expect(page.getByTestId('room-feed')).toContainText('Workspace default: workspace-model')
  await expect(page.getByTestId('room-feed')).toContainText('human:utku')
  // The agent's reply is rendered as Markdown; the question stays as typed.
  await expect(page.getByTestId('room-feed').locator('strong')).toHaveText('workspace-model')
  await expect(page.getByTestId('room-feed').locator('li li')).toHaveText(['first', 'second'])
  // The name used once is remembered: it is not typed again.
  await expect(page.getByTestId('profile')).toHaveText('human:utku')

  await page.getByRole('combobox', { name: 'Message model' }).selectOption('message-model')
  await send(page, 'What should we test?')
  await expect(page.getByTestId('room-feed')).toContainText('Message override: message-model')

  await page.getByText('Change who sits where').click()
  await page.getByRole('combobox', { name: 'Seat role' }).selectOption('planner')
  await expect(page.getByRole('combobox', { name: 'Seat agent' })).toHaveValue('pl')
  const seatModel = page.getByRole('combobox', { name: 'Seat model' })
  await expect(seatModel.locator('option[value=""]')).toContainText('workspace-model')
  await seatModel.selectOption('seat-model')
  await page.getByRole('button', { name: 'Bind seat' }).click()
  await expect(page.getByText('pl · seat-model', { exact: true })).toBeVisible()
  await shot(page, 'room')

  await running?.close()
  const reopened = await open(dir, baseUrl)
  await reopened.getByRole('link', { name: 'Settings' }).click()
  await expect(reopened.getByRole('combobox', { name: 'Default model for pl' })).toHaveValue('workspace-model')
  await reopened.getByRole('link', { name: 'Rooms', exact: true }).click()
  await reopened.getByRole('link', { name: /Design/ }).click()
  await expect(reopened.getByRole('combobox', { name: 'Message model' }).locator('option[value=""]')).toContainText('seat-model')
  await expect(reopened.locator('input[name="identity"]')).toHaveValue('utku')
  await reopened.locator('textarea[name="question"]').fill('What is next?')
  await reopened.getByRole('button', { name: 'Ask', exact: true }).click()
  await expect(reopened.getByTestId('room-feed')).toContainText('Persisted seat: seat-model')

  // A Room only answers; its text can be handed to a build, which can act.
  await expect(reopened.getByText('Here they cannot change files, run commands or use MCP servers.')).toBeVisible()
  await reopened.locator('textarea[name="question"]').fill('Make the read path.')
  await reopened.getByRole('button', { name: 'Build this instead' }).click()
  await expect(reopened.getByRole('dialog', { name: 'Build' }).locator('textarea[name="prompt"]')).toHaveValue(
    'Make the read path.',
  )
})
