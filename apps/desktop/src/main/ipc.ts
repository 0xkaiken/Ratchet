// IpcHandlers (plan §6): validate → RatchetClient. Every handler checks that
// the call comes from the app's own frame and validates its input with the
// shared zod schema before anything reaches a sidecar. Calls resolve to an
// `ApiResult`; nothing is thrown across the bridge.

import { type IpcMainInvokeEvent, dialog, ipcMain } from 'electron'
import { z } from 'zod'

import {
  type ApiResult,
  type AppInput,
  type HttpRequest,
  appSchemas,
  ratchetRequests,
  ratchetSchemas,
} from '../shared/ipc'
import { APP_METHODS, type AppMethod, RATCHET_METHODS, appChannel, ratchetChannel } from '../shared/methods'
import { request } from './client'
import { ConfigRefusal, addAgent, readSetup, removeAgent, setAgentModel, setRole } from './config'
import { isAppUrl } from './security'
import type { SettingsStore } from './settings'
import type { Workspaces } from './workspaces'

const failure = (code: string, message: string): ApiResult => ({ ok: false, status: 0, code, message })
const success = (data: unknown): ApiResult => ({ ok: true, status: 200, data })

export function registerIpc(workspaces: Workspaces, settings: SettingsStore, devUrl: string | undefined): void {
  const trusted = (event: IpcMainInvokeEvent): boolean => isAppUrl(event.senderFrame?.url ?? '', devUrl)

  for (const method of RATCHET_METHODS) {
    ipcMain.handle(ratchetChannel(method), async (event, raw: unknown) => {
      if (!trusted(event)) return failure('forbidden', 'untrusted sender')
      const parsed = ratchetSchemas[method].safeParse(raw)
      if (!parsed.success) return failure('invalid_input', z.prettifyError(parsed.error))
      const input = parsed.data as { workspace: string }
      const connection = workspaces.connection(input.workspace)
      if (!connection) return failure('sidecar_unavailable', 'the workspace sidecar is not ready')
      const build = ratchetRequests[method] as (input: unknown) => HttpRequest
      return request(connection, build(input))
    })
  }

  const pickFolder = async (title: string): Promise<string | null> => {
    const picked = await dialog.showOpenDialog({ title, properties: ['openDirectory', 'createDirectory'] })
    return picked.canceled ? null : (picked.filePaths[0] ?? null)
  }

  /**
   * Apply one edit to a workspace's ratchet.yaml, then ask its engine to read
   * the file. A configuration the engine refuses is rolled back, so the
   * file on disk is always one the engine accepts.
   */
  const editConfig = async (workspace: string, edit: (root: string) => () => void): Promise<ApiResult> => {
    const root = workspaces.path(workspace)
    const connection = workspaces.connection(workspace)
    if (!root || !connection) return failure('sidecar_unavailable', 'the workspace engine is not ready')
    let undo: () => void
    try {
      undo = edit(root)
    } catch (err) {
      if (err instanceof ConfigRefusal) return failure('config_refused', err.message)
      throw err
    }
    const check = await request(connection, { method: 'GET', path: '/v1/status/report' })
    if (!check.ok) {
      undo()
      return failure('config_refused', check.message)
    }
    return success(readSetup(root))
  }

  const handlers: { [M in AppMethod]: (input: z.output<(typeof appSchemas)[M]>) => Promise<ApiResult> } = {
    listWorkspaces: async () => success(workspaces.list()),
    openWorkspace: async (input: AppInput<'openWorkspace'>) => {
      const path = input.path ?? (await pickFolder('Open a Ratchet workspace'))
      if (!path) return failure('cancelled', 'no folder chosen')
      const opened = await workspaces.open(path)
      settings.remember(opened.path)
      return success(opened)
    },
    initWorkspace: async (input: AppInput<'initWorkspace'>) => {
      const path = input.path ?? (await pickFolder('Initialize a Ratchet workspace'))
      if (!path) return failure('cancelled', 'no folder chosen')
      const opened = await workspaces.init(path)
      settings.remember(opened.path)
      return success(opened)
    },
    closeWorkspace: async (input) => {
      await workspaces.close(input.workspace)
      return success(null)
    },
    restartSidecar: async (input) => {
      await workspaces.restart(input.workspace)
      return success(workspaces.info(input.workspace))
    },
    sidecarInfo: async (input) => {
      const info = workspaces.info(input.workspace)
      return info ? success(info) : failure('not_found', 'workspace is not open')
    },
    getSettings: async () => success(settings.get()),
    setSettings: async (input) => {
      const patch: Parameters<SettingsStore['update']>[0] = {}
      if (input.identity !== undefined) patch.identity = input.identity
      if (input.theme !== undefined) patch.theme = input.theme
      if (input.roomModels) {
        const { workspace, models } = input.roomModels
        patch.roomModelDefaults = { ...settings.get().roomModelDefaults, [workspace]: models }
      }
      if (input.mcpSelection) {
        const { workspace, agent, servers } = input.mcpSelection
        const current = settings.get().mcpServers
        patch.mcpServers = {
          ...current,
          [workspace]: { ...current[workspace], [agent]: [...new Set(servers)].sort() },
        }
      }
      return success(settings.update(patch))
    },
    agentSetup: async (input) => {
      const root = workspaces.path(input.workspace)
      if (!root) return failure('not_found', 'workspace is not open')
      try {
        return success(readSetup(root))
      } catch (err) {
        if (err instanceof ConfigRefusal) return failure('config_refused', err.message)
        throw err
      }
    },
    addAgent: async ({ workspace, ...agent }) => editConfig(workspace, (root) => addAgent(root, agent)),
    removeAgent: async (input) => editConfig(input.workspace, (root) => removeAgent(root, input.name)),
    setAgentModel: async (input) =>
      editConfig(input.workspace, (root) => setAgentModel(root, input.name, input.model)),
    setRole: async (input) => editConfig(input.workspace, (root) => setRole(root, input.role, input.agent)),
  }

  for (const method of APP_METHODS) {
    ipcMain.handle(appChannel(method), async (event, raw: unknown) => {
      if (!trusted(event)) return failure('forbidden', 'untrusted sender')
      const parsed = appSchemas[method].safeParse(raw ?? {})
      if (!parsed.success) return failure('invalid_input', z.prettifyError(parsed.error))
      try {
        const handler = handlers[method] as (input: unknown) => Promise<ApiResult>
        return await handler(parsed.data)
      } catch (err) {
        return failure('failed', (err as Error).message)
      }
    })
  }
}
