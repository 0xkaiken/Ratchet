// The ratchet-ops methods `window.ratchet` exposes, one IPC channel each
// (`ratchet:<name>`). Kept free of dependencies: the sandboxed preload
// imports only this list.

export const RATCHET_METHODS = [
  // P9 (R7.2)
  'status',
  'agents',
  'events',
  'createTask',
  'sendMessage',
  'approve',
  'room',
  'roomGraph',
  'startDiscussion',
  // R8.2 reads (statusReport: after R8, for the Agents screen)
  'statusReport',
  'agentModels',
  'agentMcpServers',
  'history',
  'run',
  'task',
  'why',
  'discussion',
  'discussions',
  'rooms',
  // R8.2 Room commands
  'createRoom',
  'resumeRoom',
  'closeRoom',
  'bindSeat',
  'freezeRoom',
  // R8.2 long-running operations
  'startAsk',
  'startBuild',
  'startContinue',
  'startDiscuss',
  'startRoomAsk',
  'startRoomDecide',
  'operations',
  'operation',
] as const

export type RatchetMethod = (typeof RATCHET_METHODS)[number]

/** App-level methods handled by the main process itself. */
export const APP_METHODS = [
  'listWorkspaces',
  'openWorkspace',
  'initWorkspace',
  'closeWorkspace',
  'restartSidecar',
  'sidecarInfo',
  'getSettings',
  'setSettings',
  // Agent setup: edits to the workspace's ratchet.yaml
  'agentSetup',
  'addAgent',
  'removeAgent',
  'setAgentModel',
  'setRole',
] as const

export type AppMethod = (typeof APP_METHODS)[number]

/** Main → renderer push channels. */
export const EVENT_CHANNEL = 'ratchet:event'
export const SIDECAR_CHANNEL = 'ratchet:sidecar'

export const ratchetChannel = (method: RatchetMethod): string => `ratchet:${method}`
export const appChannel = (method: AppMethod): string => `app:${method}`
