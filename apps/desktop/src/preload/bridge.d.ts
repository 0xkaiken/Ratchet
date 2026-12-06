// The renderer's view of `window.relay` (see src/preload/index.ts).

import type {
  AgentSetup,
  ApiResult,
  AppInput,
  RelayEvent,
  RelayInput,
  SidecarInfo,
  SidecarStateEvent,
  Settings,
  WorkspaceInfo,
} from '../shared/ipc'
import type { RelayMethod } from '../shared/methods'

type RelayCalls = { [M in RelayMethod]: (input: RelayInput<M>) => Promise<ApiResult> }

export interface RelayBridge extends RelayCalls {
  listWorkspaces(input?: AppInput<'listWorkspaces'>): Promise<ApiResult<WorkspaceInfo[]>>
  openWorkspace(input?: AppInput<'openWorkspace'>): Promise<ApiResult<WorkspaceInfo>>
  initWorkspace(input?: AppInput<'initWorkspace'>): Promise<ApiResult<WorkspaceInfo>>
  closeWorkspace(input: AppInput<'closeWorkspace'>): Promise<ApiResult<null>>
  restartSidecar(input: AppInput<'restartSidecar'>): Promise<ApiResult<SidecarInfo>>
  sidecarInfo(input: AppInput<'sidecarInfo'>): Promise<ApiResult<SidecarInfo>>
  getSettings(input?: AppInput<'getSettings'>): Promise<ApiResult<Settings>>
  setSettings(input: AppInput<'setSettings'>): Promise<ApiResult<Settings>>
  agentSetup(input: AppInput<'agentSetup'>): Promise<ApiResult<AgentSetup>>
  addAgent(input: AppInput<'addAgent'>): Promise<ApiResult<AgentSetup>>
  removeAgent(input: AppInput<'removeAgent'>): Promise<ApiResult<AgentSetup>>
  setAgentModel(input: AppInput<'setAgentModel'>): Promise<ApiResult<AgentSetup>>
  setRole(input: AppInput<'setRole'>): Promise<ApiResult<AgentSetup>>
  onEvent(listener: (payload: RelayEvent) => void): () => void
  onSidecarState(listener: (payload: SidecarStateEvent) => void): () => void
}

declare global {
  interface Window {
    relay: RelayBridge
  }
}
