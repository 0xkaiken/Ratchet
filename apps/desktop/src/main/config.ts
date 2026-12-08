// Agent setup for a workspace: which coding agents are installed on this
// computer, and edits to the agents and role bindings in `ratchet.yaml`.
// Only non-secret facts are ever written (SPEC App. B.3): a name, an
// adapter and a grant. Comments and every other key in the file are kept.

import { randomUUID } from 'node:crypto'
import { existsSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { delimiter, isAbsolute, join } from 'node:path'

import { type Document, isMap, isScalar, parseDocument } from 'yaml'

import type { AgentSetup, RunnerAdapter } from '../shared/ipc'

/** The coding agents Ratchet has adapters for, and the command each one runs. */
export const RUNNERS: { adapter: RunnerAdapter; label: string; command: string; canEdit: boolean }[] = [
  { adapter: 'claude_code', label: 'Claude Code', command: 'claude', canEdit: true },
  { adapter: 'codex_cli', label: 'Codex', command: 'codex', canEdit: true },
  // Its adapter refuses a write grant: the CLI has no per-run permission flag.
  { adapter: 'antigravity_cli', label: 'Antigravity', command: 'agy', canEdit: false },
]

const CONFIG = 'ratchet.yaml'
const HEADER =
  '# Ratchet configuration - coding agents and role bindings (SPEC App. B.2).\n' +
  '# Each runner owns its own authentication (OAuth / CLI login); never put secrets here.\n'

/** A refusal the user can act on; its message is shown as is. */
export class ConfigRefusal extends Error {}

/** Whether `command` is on PATH. Relative PATH entries are never searched. */
export function onPath(command: string, env: NodeJS.ProcessEnv = process.env): boolean {
  const extensions =
    process.platform === 'win32' ? ['', ...(env.PATHEXT ?? '.COM;.EXE;.BAT;.CMD').split(';').filter(Boolean)] : ['']
  return (env.PATH ?? env.Path ?? '')
    .split(delimiter)
    .filter((dir) => dir && isAbsolute(dir))
    .some((dir) =>
      extensions.some((extension) => {
        try {
          return statSync(join(dir, command + extension)).isFile()
        } catch {
          return false
        }
      }),
    )
}

function load(root: string): Document {
  const file = join(root, CONFIG)
  const doc = parseDocument(existsSync(file) ? readFileSync(file, 'utf8') : HEADER)
  const [error] = doc.errors
  if (error) throw new ConfigRefusal(`ratchet.yaml could not be read: ${error.message}`)
  for (const key of ['agents', 'roles']) {
    const node = doc.get(key, true)
    if (node !== undefined && !isMap(node) && !(isScalar(node) && node.value === null)) {
      throw new ConfigRefusal(`ratchet.yaml: '${key}' is not a mapping, so it cannot be edited here.`)
    }
  }
  return doc
}

/** A mapping's string entries, in document order. */
function entries(doc: Document, key: string): [name: string, value: unknown][] {
  const node = doc.get(key, true)
  if (!isMap(node)) return []
  return node.items.flatMap((pair) => {
    const name = isScalar(pair.key) ? String(pair.key.value) : null
    return name === null ? [] : [[name, doc.getIn([key, name])] as [string, unknown]]
  })
}

const adapterOf = (doc: Document, name: string): string => {
  const adapter = doc.getIn(['agents', name, 'adapter'])
  return typeof adapter === 'string' ? adapter : ''
}

/** What the Agents screen shows: the file's agents and roles, and what is installed. */
export function readSetup(root: string, env: NodeJS.ProcessEnv = process.env): AgentSetup {
  const doc = load(root)
  const agents = entries(doc, 'agents').map(([name]) => ({ name, adapter: adapterOf(doc, name) }))
  return {
    agents,
    roles: Object.fromEntries(
      entries(doc, 'roles').flatMap(([role, agent]) => (typeof agent === 'string' ? [[role, agent]] : [])),
    ),
    runners: RUNNERS.map((runner) => ({
      ...runner,
      installed: onPath(runner.command, env),
      configuredAs: agents.filter((agent) => agent.adapter === runner.adapter).map((agent) => agent.name),
    })),
  }
}

/** An empty `key:` (null scalar) or flow `{}` becomes a block mapping for readable entries. */
function ensureMap(doc: Document, key: string): void {
  const node = doc.get(key, true)
  if (!isMap(node)) doc.set(key, doc.createNode({}))
  else if (node.flow && node.items.length === 0) node.flow = false
}

/**
 * Write the edited document and return a function that puts the previous
 * file back, for when the engine refuses the new configuration.
 */
function save(root: string, doc: Document): () => void {
  const file = join(root, CONFIG)
  const previous = existsSync(file) ? readFileSync(file, 'utf8') : null
  const write = (text: string): void => {
    const temporary = `${file}.${randomUUID()}.tmp`
    try {
      writeFileSync(temporary, text, { flag: 'wx' })
      renameSync(temporary, file)
    } finally {
      rmSync(temporary, { force: true })
    }
  }
  // Keep the file's own layout: no re-wrapping, no padding added to `[a, b]`.
  write(doc.toString({ lineWidth: 0, flowCollectionPadding: false }))
  return () => (previous === null ? rmSync(file, { force: true }) : write(previous))
}

export function addAgent(
  root: string,
  input: { name: string; adapter: RunnerAdapter; grant?: 'read_only' | 'workspace_write' },
): () => void {
  const doc = load(root)
  if (doc.hasIn(['agents', input.name])) {
    throw new ConfigRefusal(`An agent named '${input.name}' is already in this workspace.`)
  }
  ensureMap(doc, 'agents')
  doc.setIn(
    ['agents', input.name],
    doc.createNode({
      backend: 'runner',
      adapter: input.adapter,
      ...(input.grant ? { runner: { grant: input.grant } } : {}),
    }),
  )
  return save(root, doc)
}

export function removeAgent(root: string, name: string): () => void {
  const doc = load(root)
  if (!doc.hasIn(['agents', name])) throw new ConfigRefusal(`No agent named '${name}' is in this workspace.`)
  const roles = entries(doc, 'roles').flatMap(([role, agent]) => (agent === name ? [role] : []))
  if (roles.length > 0) {
    throw new ConfigRefusal(`'${name}' still holds a role (${roles.join(', ')}). Give that role to another agent first.`)
  }
  if (doc.get('reviewer') === name) {
    throw new ConfigRefusal(`'${name}' is the build reviewer ('reviewer:' in ratchet.yaml). Change that first.`)
  }
  doc.deleteIn(['agents', name])
  return save(root, doc)
}

/** Set the model an agent runs with, or clear it with `null`. */
export function setAgentModel(root: string, name: string, model: string | null): () => void {
  const doc = load(root)
  if (!doc.hasIn(['agents', name])) throw new ConfigRefusal(`No agent named '${name}' is in this workspace.`)
  if (model === null) doc.deleteIn(['agents', name, 'model'])
  else doc.setIn(['agents', name, 'model'], model)
  return save(root, doc)
}

/** Bind `role` to `agent`, or clear the binding with `null`. */
export function setRole(root: string, role: string, agent: string | null): () => void {
  const doc = load(root)
  if (agent === null) {
    doc.deleteIn(['roles', role])
    const roles = doc.get('roles', true)
    if (isMap(roles) && roles.items.length === 0) doc.delete('roles')
  } else {
    if (!doc.hasIn(['agents', agent])) throw new ConfigRefusal(`No agent named '${agent}' is in this workspace.`)
    ensureMap(doc, 'roles')
    doc.setIn(['roles', role], agent)
  }
  return save(root, doc)
}
