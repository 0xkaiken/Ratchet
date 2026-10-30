// The preload (plan §6): one frozen object, `window.relay`, whose methods
// map 1:1 to relay-ops (plus the app-level workspace methods). It holds no
// token, opens no socket and exposes no Electron API.

import { contextBridge, ipcRenderer } from 'electron'

import {
  APP_METHODS,
  EVENT_CHANNEL,
  RELAY_METHODS,
  SIDECAR_CHANNEL,
  appChannel,
  relayChannel,
} from '../shared/methods'

type Listener = (payload: unknown) => void

function subscribe(channel: string, listener: Listener): () => void {
  const handler = (_event: Electron.IpcRendererEvent, payload: unknown): void => listener(payload)
  ipcRenderer.on(channel, handler)
  return () => {
    ipcRenderer.removeListener(channel, handler)
  }
}

const api: Record<string, unknown> = {}
for (const method of RELAY_METHODS) {
  api[method] = (input: unknown) => ipcRenderer.invoke(relayChannel(method), input)
}
for (const method of APP_METHODS) {
  api[method] = (input: unknown) => ipcRenderer.invoke(appChannel(method), input ?? {})
}
api.onEvent = (listener: Listener) => subscribe(EVENT_CHANNEL, listener)
api.onSidecarState = (listener: Listener) => subscribe(SIDECAR_CHANNEL, listener)

contextBridge.exposeInMainWorld('relay', Object.freeze(api))
