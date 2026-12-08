// ratchet.yaml edits made from the Agents screen: what is written, what is
// kept, what is refused, and that an edit can be put back.

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { delimiter, join } from 'node:path'

import { afterEach, describe, expect, it } from 'vitest'

import { ConfigRefusal, addAgent, onPath, readSetup, removeAgent, setRole } from './config'

const DEFAULT = [
  '# Ratchet configuration - non-secret provider facts only (SPEC App. B.3).',
  '# API keys come from the environment; never put them in this file.',
  'agents:',
  '  gpt:',
  '    backend: api',
  '    adapter: openai',
  '    model: gpt-4o-mini',
  '# Phase 2: runner-backed adapters own their own authentication.',
  '# codex:  {backend: runner, adapter: codex_cli}',
  'verification:',
  "  program: 'cargo'",
  "  args: ['test']",
  '',
].join('\n')

const dirs: string[] = []
function workspace(yaml: string | null = DEFAULT): string {
  const dir = mkdtempSync(join(tmpdir(), 'ratchet-desktop-config-'))
  dirs.push(dir)
  if (yaml !== null) writeFileSync(join(dir, 'ratchet.yaml'), yaml)
  return dir
}
const read = (dir: string): string => readFileSync(join(dir, 'ratchet.yaml'), 'utf8')

afterEach(() => {
  for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true })
})

describe('addAgent', () => {
  it('adds a coding agent and keeps comments and every other key', () => {
    const dir = workspace()
    addAgent(dir, { name: 'claude', adapter: 'claude_code', grant: 'workspace_write' })
    const text = read(dir)
    expect(text).toContain('# API keys come from the environment; never put them in this file.')
    expect(text).toContain('# codex:  {backend: runner, adapter: codex_cli}')
    expect(text).toContain("args: ['test']")
    expect(text).toContain(
      ['  claude:', '    backend: runner', '    adapter: claude_code', '    runner:', '      grant: workspace_write'].join('\n'),
    )
    expect(readSetup(dir).agents).toEqual([
      { name: 'gpt', adapter: 'openai' },
      { name: 'claude', adapter: 'claude_code' },
    ])
  })

  it('writes no grant when none is given', () => {
    const dir = workspace()
    addAgent(dir, { name: 'agy', adapter: 'antigravity_cli' })
    expect(read(dir)).toContain(
      ['  agy:', '    backend: runner', '    adapter: antigravity_cli', '# Phase 2:'].join('\n'),
    )
    expect(read(dir)).not.toContain('grant')
  })

  it('refuses a name that is taken', () => {
    const dir = workspace()
    expect(() => addAgent(dir, { name: 'gpt', adapter: 'codex_cli' })).toThrow(ConfigRefusal)
    expect(read(dir)).toBe(DEFAULT)
  })

  it('starts a file when the workspace has none, and an empty `agents:`', () => {
    const missing = workspace(null)
    addAgent(missing, { name: 'codex', adapter: 'codex_cli' })
    expect(readSetup(missing).agents).toEqual([{ name: 'codex', adapter: 'codex_cli' }])

    const empty = workspace('agents:\n')
    addAgent(empty, { name: 'codex', adapter: 'codex_cli' })
    expect(readSetup(empty).agents).toEqual([{ name: 'codex', adapter: 'codex_cli' }])
  })

  it('refuses a file it cannot read, and leaves it alone', () => {
    const broken = 'agents:\n  gpt: {backend: api\n'
    const dir = workspace(broken)
    expect(() => addAgent(dir, { name: 'codex', adapter: 'codex_cli' })).toThrow(/could not be read/)
    expect(read(dir)).toBe(broken)
    expect(() => readSetup(workspace('agents: [gpt]\n'))).toThrow(/not a mapping/)
  })

  it('returns an undo that restores the previous file exactly', () => {
    const dir = workspace()
    const undo = addAgent(dir, { name: 'codex', adapter: 'codex_cli' })
    expect(read(dir)).not.toBe(DEFAULT)
    undo()
    expect(read(dir)).toBe(DEFAULT)
  })
})

describe('setRole and removeAgent', () => {
  it('binds, rebinds and clears a role', () => {
    const dir = workspace()
    addAgent(dir, { name: 'codex', adapter: 'codex_cli' })
    setRole(dir, 'implementer', 'codex')
    setRole(dir, 'planner', 'gpt')
    expect(readSetup(dir).roles).toEqual({ implementer: 'codex', planner: 'gpt' })
    setRole(dir, 'planner', 'codex')
    expect(readSetup(dir).roles).toEqual({ implementer: 'codex', planner: 'codex' })
    setRole(dir, 'planner', null)
    setRole(dir, 'implementer', null)
    expect(readSetup(dir).roles).toEqual({})
    expect(read(dir)).not.toContain('roles:')
  })

  it('refuses a role for an agent the workspace does not have', () => {
    const dir = workspace()
    expect(() => setRole(dir, 'planner', 'claude')).toThrow(/No agent named 'claude'/)
  })

  it('removes an agent only once nothing points at it', () => {
    const dir = workspace(`${DEFAULT}reviewer: gpt\n`)
    addAgent(dir, { name: 'codex', adapter: 'codex_cli' })
    setRole(dir, 'implementer', 'codex')
    expect(() => removeAgent(dir, 'codex')).toThrow(/still holds a role \(implementer\)/)
    expect(() => removeAgent(dir, 'gpt')).toThrow(/build reviewer/)
    setRole(dir, 'implementer', null)
    removeAgent(dir, 'codex')
    expect(readSetup(dir).agents).toEqual([{ name: 'gpt', adapter: 'openai' }])
  })
})

describe('installed coding agents', () => {
  it('finds a command on absolute PATH entries only', () => {
    const dir = workspace(null)
    const name = process.platform === 'win32' ? 'codex.exe' : 'codex'
    writeFileSync(join(dir, name), '')
    const env = { PATH: ['.', dir].join(delimiter), PATHEXT: '.EXE' }
    expect(onPath('codex', env)).toBe(true)
    expect(onPath('claude', env)).toBe(false)
    expect(onPath('codex', { PATH: '.', PATHEXT: '.EXE' })).toBe(false)

    const setup = readSetup(workspace(), env)
    expect(setup.runners.map((h) => [h.adapter, h.installed])).toEqual([
      ['claude_code', false],
      ['codex_cli', true],
      ['antigravity_cli', false],
    ])
  })
})
