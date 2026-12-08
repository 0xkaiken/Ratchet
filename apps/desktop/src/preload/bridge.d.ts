// The renderer's view of `window.ratchet` (see src/preload/index.ts).

import type {
  AgentSetup,
  ApiResult,
  AppInput,
  RatchetEvent,
  RatchetInput,
  SidecarInfo,
  SidecarStateEvent,
  Settings,
  WorkspaceInfo,
} from '../shared/ipc'
import type { RatchetMethod } from '../shared/methods'

type RatchetCalls = { [M in RatchetMethod]: (input: RatchetInput<M>) => Promise<ApiResult> }

export interface RatchetBridge extends RatchetCalls {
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
  onEvent(listener: (payload: RatchetEvent) => void): () => void
  onSidecarState(listener: (payload: SidecarStateEvent) => void): () => void
}

declare global {
  interface Window {
    ratchet: RatchetBridge
  }
}
