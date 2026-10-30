// IpcHandlers (plan §6): validate → RelayClient. Every handler checks that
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
  relayRequests,
  relaySchemas,
} from '../shared/ipc'
import { APP_METHODS, type AppMethod, RELAY_METHODS, appChannel, relayChannel } from '../shared/methods'
import { request } from './client'
import { isAppUrl } from './security'
import type { SettingsStore } from './settings'
import type { Workspaces } from './workspaces'

const failure = (code: string, message: string): ApiResult => ({ ok: false, status: 0, code, message })
const success = (data: unknown): ApiResult => ({ ok: true, status: 200, data })

export function registerIpc(workspaces: Workspaces, settings: SettingsStore, devUrl: string | undefined): void {
  const trusted = (event: IpcMainInvokeEvent): boolean => isAppUrl(event.senderFrame?.url ?? '', devUrl)

  for (const method of RELAY_METHODS) {
    ipcMain.handle(relayChannel(method), async (event, raw: unknown) => {
      if (!trusted(event)) return failure('forbidden', 'untrusted sender')
      const parsed = relaySchemas[method].safeParse(raw)
      if (!parsed.success) return failure('invalid_input', z.prettifyError(parsed.error))
      const input = parsed.data as { workspace: string }
      const connection = workspaces.connection(input.workspace)
      if (!connection) return failure('sidecar_unavailable', 'the workspace sidecar is not ready')
      const build = relayRequests[method] as (input: unknown) => HttpRequest
      return request(connection, build(input))
    })
  }

  const pickFolder = async (title: string): Promise<string | null> => {
    const picked = await dialog.showOpenDialog({ title, properties: ['openDirectory', 'createDirectory'] })
    return picked.canceled ? null : (picked.filePaths[0] ?? null)
  }

  const handlers: { [M in AppMethod]: (input: z.output<(typeof appSchemas)[M]>) => Promise<ApiResult> } = {
    listWorkspaces: async () => success(workspaces.list()),
    openWorkspace: async (input: AppInput<'openWorkspace'>) => {
      const path = input.path ?? (await pickFolder('Open a Relay workspace'))
      if (!path) return failure('cancelled', 'no folder chosen')
      const opened = await workspaces.open(path)
      settings.remember(opened.path)
      return success(opened)
    },
    initWorkspace: async (input: AppInput<'initWorkspace'>) => {
      const path = input.path ?? (await pickFolder('Initialize a Relay workspace'))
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
      return success(settings.update(patch))
    },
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
