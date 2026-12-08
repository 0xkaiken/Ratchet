// The IPC contract: every `window.ratchet` method's input schema (validated
// in the main process before anything reaches the sidecar) and the REST
// request it maps to (plan §5, §6; endpoints in docs/plans).

import { z } from 'zod'

import type { AppMethod, RatchetMethod } from './methods'

/** The main process's key for an open workspace. */
const workspace = z.string().regex(/^[0-9a-f]{16}$/, 'unknown workspace key')
const id = z.string().min(1).max(200)
const text = z.string().min(1).max(200_000)
const model = z.string().trim().min(1).max(200)
const modelDefaults = z.record(z.string().min(1).max(200), model)
export const roomModelDefaults = z.record(workspace, modelDefaults)
const mcpNames = z.array(z.string().regex(/^[a-zA-Z0-9_-]{1,128}$/)).max(128)
const mcpAgents = z.record(z.string().min(1).max(200), mcpNames)
export const mcpServers = z.record(workspace, mcpAgents)

/** A bare human identity (`human:<name>`): no spaces, no colon. */
export const identity = z
  .string()
  .min(1, 'identity is required')
  .max(100)
  .refine((name) => !/[\s:]/.test(name), 'a bare name: no spaces or colons')

const role = z.enum([
  'planner',
  'architect',
  'implementer',
  'reviewer',
  'adversarial_reviewer',
  'critic',
  'researcher',
  'domain_expert',
  'repository_expert',
  'moderator',
  'participant',
])

const messageType = z.string().min(1).max(64)

/** A ratchet.yaml agent name the app will write: a plain word. */
const agentName = z
  .string()
  .regex(/^[a-zA-Z][a-zA-Z0-9_-]{0,63}$/, 'letters, digits, - and _, starting with a letter')
const runnerAdapter = z.enum(['claude_code', 'codex_cli', 'antigravity_cli'])
export type RunnerAdapter = z.infer<typeof runnerAdapter>

const onlyWorkspace = z.object({ workspace }).strict()
const withId = z.object({ workspace, id }).strict()

export const ratchetSchemas = {
  status: onlyWorkspace,
  statusReport: onlyWorkspace,
  agentModels: z.object({ workspace, agent: z.string().min(1).max(200) }).strict(),
  agentMcpServers: z.object({ workspace, agent: z.string().min(1).max(200) }).strict(),
  agents: onlyWorkspace,
  events: z.object({ workspace, lastSequence: z.number().int().min(0) }).strict(),
  createTask: z.object({ workspace, title: text }).strict(),
  sendMessage: z
    .object({
      workspace,
      by: identity,
      recipient: z.string().min(1).max(200),
      content: text,
      roomId: id.optional(),
      taskId: id.optional(),
      type: messageType.optional(),
    })
    .strict(),
  approve: z.object({ workspace, taskId: id, by: identity }).strict(),
  room: withId,
  roomGraph: withId,
  startDiscussion: z
    .object({ workspace, topic: text, protocol: z.string().min(1).optional() })
    .strict(),
  history: z.object({ workspace, limit: z.number().int().min(1).max(1000).optional() }).strict(),
  run: withId,
  task: withId,
  why: withId,
  discussion: withId,
  discussions: onlyWorkspace,
  rooms: onlyWorkspace,
  createRoom: z.object({ workspace, name: z.string().min(1).max(200) }).strict(),
  resumeRoom: withId,
  closeRoom: withId,
  bindSeat: z.object({ workspace, id, role, agent: z.string().min(1).max(200), model: z.union([model, z.literal('')]).optional() }).strict(),
  freezeRoom: z
    .object({
      workspace,
      id,
      by: identity,
      fromMessage: id,
      supersedes: id.optional(),
      title: z.string().min(1).max(500).optional(),
    })
    .strict(),
  startAsk: z
    .object({
      workspace,
      agent: z.string().min(1).max(200),
      prompt: text,
      role: role.optional(),
      model: z.string().min(1).max(200).optional(),
    })
    .strict(),
  startBuild: z
    .object({
      workspace,
      prompt: text,
      agent: z.string().min(1).max(200).optional(),
      model: z.string().min(1).max(200).optional(),
    })
    .strict(),
  startContinue: z
    .object({ workspace, taskId: id.optional(), settleInterrupted: z.boolean().optional() })
    .strict(),
  startDiscuss: z
    .object({
      workspace,
      topic: text.optional(),
      protocol: z.string().min(1).optional(),
      resume: id.optional(),
    })
    .strict(),
  startRoomAsk: z
    .object({ workspace, target: z.string().min(2), prompt: text, by: identity, room: id.optional(), model: model.optional() })
    .strict(),
  startRoomDecide: z
    .object({
      workspace,
      target: z.string().min(2),
      question: text,
      by: identity,
      room: id.optional(),
      model: model.optional(),
    })
    .strict(),
  operations: onlyWorkspace,
  operation: withId,
} satisfies Record<RatchetMethod, z.ZodType>

export type RatchetInput<M extends RatchetMethod> = z.input<(typeof ratchetSchemas)[M]>

export interface HttpRequest {
  method: 'GET' | 'POST'
  path: string
  body?: Record<string, unknown>
}

const seg = encodeURIComponent
const get = (path: string): HttpRequest => ({ method: 'GET', path })
const post = (path: string, body: Record<string, unknown> = {}): HttpRequest => ({
  method: 'POST',
  path,
  body,
})

type Parsed<M extends RatchetMethod> = z.output<(typeof ratchetSchemas)[M]>

/** The REST request for each method (validated input in, request out). */
export const ratchetRequests: { [M in RatchetMethod]: (input: Parsed<M>) => HttpRequest } = {
  status: () => get('/v1/status'),
  statusReport: () => get('/v1/status/report'),
  agentModels: (i) => get(`/v1/agents/${seg(i.agent)}/models`),
  agentMcpServers: (i) => get(`/v1/agents/${seg(i.agent)}/mcp-servers`),
  agents: () => get('/v1/agents'),
  events: (i) => get(`/v1/events?last_sequence=${i.lastSequence}`),
  createTask: (i) => post('/v1/tasks', { title: i.title }),
  sendMessage: (i) =>
    post('/v1/messages', {
      by: i.by,
      recipient: i.recipient,
      content: i.content,
      room_id: i.roomId ?? null,
      task_id: i.taskId ?? null,
      type: i.type ?? 'note',
    }),
  approve: (i) => post(`/v1/tasks/${seg(i.taskId)}/approve`, { by: i.by }),
  room: (i) => get(`/v1/rooms/${seg(i.id)}`),
  roomGraph: (i) => get(`/v1/rooms/${seg(i.id)}/graph`),
  startDiscussion: (i) => post('/v1/discussions', { topic: i.topic, protocol: i.protocol ?? null }),
  history: (i) => get(`/v1/history?limit=${i.limit ?? 10}`),
  run: (i) => get(`/v1/runs/${seg(i.id)}`),
  task: (i) => get(`/v1/tasks/${seg(i.id)}`),
  why: (i) => get(`/v1/decisions/${seg(i.id)}/why`),
  discussion: (i) => get(`/v1/discussions/${seg(i.id)}`),
  discussions: () => get('/v1/discussions'),
  rooms: () => get('/v1/rooms'),
  createRoom: (i) => post('/v1/rooms', { name: i.name }),
  resumeRoom: (i) => post(`/v1/rooms/${seg(i.id)}/resume`),
  closeRoom: (i) => post(`/v1/rooms/${seg(i.id)}/close`),
  bindSeat: (i) => post(`/v1/rooms/${seg(i.id)}/seats`, { role: i.role, agent: i.agent, model: i.model }),
  freezeRoom: (i) =>
    post(`/v1/rooms/${seg(i.id)}/freeze`, {
      by: i.by,
      from_message: i.fromMessage,
      supersedes: i.supersedes ?? null,
      title: i.title ?? null,
    }),
  startAsk: (i) =>
    post('/v1/operations/ask', {
      agent: i.agent,
      prompt: i.prompt,
      role: i.role ?? 'researcher',
      model: i.model ?? null,
    }),
  startBuild: (i) =>
    post('/v1/operations/build', {
      prompt: i.prompt,
      agent: i.agent ?? null,
      model: i.model ?? null,
    }),
  startContinue: (i) =>
    post('/v1/operations/continue', {
      task_id: i.taskId ?? null,
      settle_interrupted: i.settleInterrupted ?? false,
    }),
  startDiscuss: (i) =>
    post('/v1/operations/discuss', {
      topic: i.topic ?? null,
      protocol: i.protocol ?? null,
      resume: i.resume ?? null,
    }),
  startRoomAsk: (i) =>
    post('/v1/operations/room-ask', {
      target: i.target,
      prompt: i.prompt,
      by: i.by,
      room: i.room ?? null,
      model: i.model,
    }),
  startRoomDecide: (i) =>
    post('/v1/operations/room-decide', {
      target: i.target,
      question: i.question,
      by: i.by,
      room: i.room ?? null,
      model: i.model,
    }),
  operations: () => get('/v1/operations'),
  operation: (i) => get(`/v1/operations/${seg(i.id)}`),
}

/** What every `window.ratchet` call resolves to; IPC never throws. */
export type ApiResult<T = unknown> =
  | { ok: true; status: number; data: T }
  | { ok: false; status: number; code: string; message: string }

// ---------------------------------------------------------------------------
// App-level methods
// ---------------------------------------------------------------------------

export const appSchemas = {
  listWorkspaces: z.object({}).strict(),
  /** `path` omitted: the main process shows a folder picker. */
  openWorkspace: z.object({ path: z.string().min(1).optional() }).strict(),
  initWorkspace: z.object({ path: z.string().min(1).optional() }).strict(),
  closeWorkspace: onlyWorkspace,
  restartSidecar: onlyWorkspace,
  sidecarInfo: onlyWorkspace,
  getSettings: z.object({}).strict(),
  setSettings: z
    .object({
      identity: identity.nullable().optional(),
      theme: z.enum(['system', 'light', 'dark']).optional(),
      roomModels: z.object({ workspace, models: modelDefaults }).strict().optional(),
      mcpSelection: z.object({ workspace, agent: z.string().min(1).max(200), servers: mcpNames }).strict().optional(),
    })
    .strict(),
  agentSetup: onlyWorkspace,
  addAgent: z
    .object({
      workspace,
      name: agentName,
      adapter: runnerAdapter,
      grant: z.enum(['read_only', 'workspace_write']).optional(),
    })
    .strict(),
  removeAgent: z.object({ workspace, name: z.string().min(1).max(200) }).strict(),
  /** `model: null` clears it. */
  setAgentModel: z.object({ workspace, name: z.string().min(1).max(200), model: model.nullable() }).strict(),
  /** `agent: null` clears the role's binding. */
  setRole: z.object({ workspace, role, agent: z.string().min(1).max(200).nullable() }).strict(),
} satisfies Record<AppMethod, z.ZodType>

export type AppInput<M extends AppMethod> = z.input<(typeof appSchemas)[M]>

export type SidecarState = 'starting' | 'ready' | 'restarting' | 'stopped' | 'failed'

export interface WorkspaceInfo {
  key: string
  path: string
  name: string
  state: SidecarState
}

export interface SidecarInfo {
  workspace: string
  state: SidecarState
  pid: number | null
  port: number | null
  version: string | null
  schemaVersion: number | null
  restarts: number
  /** The sidecar's recent stderr lines, oldest first. */
  log: string[]
}

export interface Settings {
  /** Saved explicitly by the user; prefills identity fields, never inferred. */
  identity: string | null
  theme: 'system' | 'light' | 'dark'
  recent: { path: string; openedAt: string }[]
  roomModelDefaults: z.infer<typeof roomModelDefaults>
  mcpServers: z.infer<typeof mcpServers>
}

/** The Agents screen's view of ratchet.yaml and of this computer. */
export interface AgentSetup {
  agents: { name: string; adapter: string }[]
  /** Role → agent name, as bound under `roles:`. */
  roles: Record<string, string>
  runners: {
    adapter: RunnerAdapter
    label: string
    command: string
    /** Whether its adapter accepts a grant that lets it change files. */
    canEdit: boolean
    installed: boolean
    /** The workspace agents that already use this adapter. */
    configuredAs: string[]
  }[]
}

export interface SidecarStateEvent {
  workspace: string
  state: SidecarState
}

export interface RatchetEvent {
  workspace: string
  event: Record<string, unknown> & { sequence: number; type: string }
}
