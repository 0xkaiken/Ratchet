// Renderer access to `window.ratchet`: unwrap `ApiResult`s into values or
// typed errors (for TanStack Query), and subscribe to sidecar state and
// ledger events (docs/plans/r8.3-desktop-design.md §7).

import { useQueryClient } from '@tanstack/react-query'
import { useEffect, useState } from 'react'

import type { ApiResult, SidecarState } from '../../../shared/ipc'

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message)
    this.name = 'ApiError'
  }
}

export const ratchet = (): Window['ratchet'] => window.ratchet

/** The value of a successful call; a refusal becomes an `ApiError`. */
export async function unwrap<T>(call: Promise<ApiResult>): Promise<T> {
  const result = await call
  if (!result.ok) throw new ApiError(result.status, result.code, result.message)
  return result.data as T
}

/** A workspace's sidecar state, following pushes from the main process. */
export function useSidecarState(workspace: string, initial: SidecarState): SidecarState {
  const [state, setState] = useState(initial)
  useEffect(() => {
    setState(initial)
    return ratchet().onSidecarState((payload) => {
      if (payload.workspace === workspace) setState(payload.state)
    })
  }, [workspace, initial])
  return state
}

/** Event type prefixes → the query keys they make stale (design §7). */
const INVALIDATES: [prefix: string, keys: string[]][] = [
  ['task_created', ['status', 'task']],
  ['state_transitioned', ['status', 'task']],
  ['evidence_recorded', ['status', 'task']],
  ['approval_', ['status', 'task']],
  ['agent_run_', ['history', 'task', 'run']],
  ['build_run_dispatched', ['history', 'task', 'run']],
  ['artifact_created', ['task', 'run']],
  ['finding_recorded', ['task', 'run']],
  ['tool_', ['task', 'run']],
  ['message_', ['rooms', 'room', 'room-graph']],
  ['decision_', ['rooms', 'room', 'room-graph']],
  ['room_', ['rooms', 'room', 'room-graph']],
  ['run_session_resume_rejected', ['rooms', 'room', 'room-graph']],
  ['protocol_outcome_recorded', ['discussion', 'discussions', 'status']],
]

export function invalidatedBy(type: string): string[] {
  return [...new Set(INVALIDATES.filter(([prefix]) => type.startsWith(prefix)).flatMap(([, keys]) => keys))]
}

/** Keep a workspace's queries fresh from its event stream. */
export function useEventInvalidation(workspace: string): void {
  const queries = useQueryClient()
  useEffect(
    () =>
      ratchet().onEvent(({ workspace: from, event }) => {
        if (from !== workspace) return
        for (const key of invalidatedBy(event.type)) {
          void queries.invalidateQueries({ queryKey: [workspace, key] })
        }
      }),
    [workspace, queries],
  )
}
