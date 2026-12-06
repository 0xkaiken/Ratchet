// The relay-ops methods `window.relay` exposes, one IPC channel each
// (`relay:<name>`). Kept free of dependencies: the sandboxed preload
// imports only this list.

export const RELAY_METHODS = [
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

export type RelayMethod = (typeof RELAY_METHODS)[number]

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
  // Agent setup: edits to the workspace's relay.yaml
  'agentSetup',
  'addAgent',
  'removeAgent',
  'setAgentModel',
  'setRole',
] as const

export type AppMethod = (typeof APP_METHODS)[number]

/** Main → renderer push channels. */
export const EVENT_CHANNEL = 'relay:event'
export const SIDECAR_CHANNEL = 'relay:sidecar'

export const relayChannel = (method: RelayMethod): string => `relay:${method}`
export const appChannel = (method: AppMethod): string => `app:${method}`
