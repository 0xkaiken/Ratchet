// ratchet.yaml edits made from the Agents screen: what is written, what is
// kept, what is refused, and that an edit can be put back.

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { delimiter, join } from 'node:path'

import { afterEach, describe, expect, it } from 'vitest'

import { ConfigRefusal, addAgent, onPath, readSetup, removeAgent, setRole } from './config'

const DEFAULT = [
  '# Ratchet configuration - coding agents and role bindings (SPEC App. B.2).',
  '# Each runner owns its own authentication (OAuth / CLI login); never put secrets here.',
  'agents:',
  '  codex:',
  '    backend: runner',
  '    adapter: codex_cli',
  '# Example coding-agent runners:',
  '# claude: {backend: runner, adapter: claude_code}',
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
    expect(text).toContain('# Each runner owns its own authentication (OAuth / CLI login); never put secrets here.')
    expect(text).toContain('# claude: {backend: runner, adapter: claude_code}')
    expect(text).toContain("args: ['test']")
    expect(text).toContain(
      ['  claude:', '    backend: runner', '    adapter: claude_code', '    runner:', '      grant: workspace_write'].join('\n'),
    )
    expect(readSetup(dir).agents).toEqual([
      { name: 'codex', adapter: 'codex_cli' },
      { name: 'claude', adapter: 'claude_code' },
    ])
  })

  it('writes no grant when none is given', () => {
    const dir = workspace()
    addAgent(dir, { name: 'agy', adapter: 'antigravity_cli' })
    expect(read(dir)).toContain(
      ['  agy:', '    backend: runner', '    adapter: antigravity_cli', '# Example coding-agent runners:'].join('\n'),
    )
    expect(read(dir)).not.toContain('grant')
  })

  it('refuses a name that is taken', () => {
    const dir = workspace()
    expect(() => addAgent(dir, { name: 'codex', adapter: 'codex_cli' })).toThrow(ConfigRefusal)
    expect(read(dir)).toBe(DEFAULT)
  })

  it('starts a file when the workspace has none, and an empty `agents:`', () => {
    const missing = workspace(null)
    addAgent(missing, { name: 'codex', adapter: 'codex_cli' })
    expect(readSetup(missing).agents).toEqual([{ name: 'codex', adapter: 'codex_cli' }])

    const empty = workspace('agents:\n')
    addAgent(empty, { name: 'codex', adapter: 'codex_cli' })
    expect(readSetup(empty).agents).toEqual([{ name: 'codex', adapter: 'codex_cli' }])

    const emptyMap = workspace('agents: {}\n')
    addAgent(emptyMap, { name: 'codex', adapter: 'codex_cli', grant: 'workspace_write' })
    expect(readSetup(emptyMap).agents).toEqual([{ name: 'codex', adapter: 'codex_cli' }])
    expect(read(emptyMap)).toContain(['  codex:', '    backend: runner', '    adapter: codex_cli'].join('\n'))
  })

  it('refuses a file it cannot read, and leaves it alone', () => {
    const broken = 'agents:\n  codex: {backend: runner\n'
    const dir = workspace(broken)
    expect(() => addAgent(dir, { name: 'claude', adapter: 'claude_code' })).toThrow(/could not be read/)
    expect(read(dir)).toBe(broken)
    expect(() => readSetup(workspace('agents: [codex]\n'))).toThrow(/not a mapping/)
  })

  it('returns an undo that restores the previous file exactly', () => {
    const dir = workspace()
    const undo = addAgent(dir, { name: 'claude', adapter: 'claude_code' })
    expect(read(dir)).not.toBe(DEFAULT)
    undo()
    expect(read(dir)).toBe(DEFAULT)
  })
})

describe('setRole and removeAgent', () => {
  it('binds, rebinds and clears a role', () => {
    const dir = workspace()
    addAgent(dir, { name: 'claude', adapter: 'claude_code' })
    setRole(dir, 'implementer', 'claude')
    setRole(dir, 'planner', 'codex')
    expect(readSetup(dir).roles).toEqual({ implementer: 'claude', planner: 'codex' })
    setRole(dir, 'planner', 'claude')
    expect(readSetup(dir).roles).toEqual({ implementer: 'claude', planner: 'claude' })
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
    const dir = workspace(`${DEFAULT}reviewer: codex\n`)
    addAgent(dir, { name: 'claude', adapter: 'claude_code' })
    setRole(dir, 'implementer', 'claude')
    expect(() => removeAgent(dir, 'claude')).toThrow(/still holds a role \(implementer\)/)
    expect(() => removeAgent(dir, 'codex')).toThrow(/build reviewer/)
    setRole(dir, 'implementer', null)
    removeAgent(dir, 'claude')
    expect(readSetup(dir).agents).toEqual([{ name: 'codex', adapter: 'codex_cli' }])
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
