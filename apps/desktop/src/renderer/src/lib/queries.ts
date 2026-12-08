// Query hooks over `window.ratchet`, keyed `[workspace, kind, ...]` so the
// event stream can invalidate them (lib/ratchet.ts), and `useOperation` for
// the 202 operations: start, poll until settled, then refresh.

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import type { RatchetInput, Settings } from '../../../shared/ipc'
import type { ModelOption } from '../../../shared/api/ModelOption'
import { ratchet, unwrap } from './ratchet'
import type {
  AgentRow,
  DiscussionView,
  Operation,
  Provenance,
  Room,
  RoomGraph,
  RoomState,
  Run,
  RunDetail,
  FeedEntry,
  Status,
  StatusReport,
  TaskLedger,
} from './types'

const POLL_MS = 500

export const useStatus = (ws: string) =>
  useQuery({ queryKey: [ws, 'status'], queryFn: () => unwrap<Status>(ratchet().status({ workspace: ws })) })

/**
 * The configured agents as `ratchet status` reports them: model and auth
 * statement included (`GET /v1/agents` carries neither).
 */
export const useAgents = (ws: string) =>
  useQuery({
    queryKey: [ws, 'agents'],
    queryFn: async () => {
      const report = await unwrap<StatusReport>(ratchet().statusReport({ workspace: ws }))
      return report.state === 'ready' ? report.agents : ([] as AgentRow[])
    },
  })

export const useAgentModels = (ws: string, agent: string) =>
  useQuery({
    queryKey: ['agent-models', ws, agent],
    queryFn: () => unwrap<ModelOption[]>(ratchet().agentModels({ workspace: ws, agent })),
    enabled: !!agent,
    staleTime: 5 * 60_000,
    retry: false,
  })

export const useRooms = (ws: string) =>
  useQuery({ queryKey: [ws, 'rooms'], queryFn: () => unwrap<RoomState[]>(ratchet().rooms({ workspace: ws })) })

export const useRoom = (ws: string, id: string) =>
  useQuery({
    queryKey: [ws, 'room', id],
    queryFn: () => unwrap<{ room: Room; feed: FeedEntry[] }>(ratchet().room({ workspace: ws, id })),
  })

export const useRoomGraph = (ws: string, id: string) =>
  useQuery({
    queryKey: [ws, 'room-graph', id],
    queryFn: () => unwrap<RoomGraph>(ratchet().roomGraph({ workspace: ws, id })),
  })

export const useDiscussions = (ws: string) =>
  useQuery({
    queryKey: [ws, 'discussions'],
    queryFn: () => unwrap<DiscussionView[]>(ratchet().discussions({ workspace: ws })),
  })

export const useDiscussion = (ws: string, id: string) =>
  useQuery({
    queryKey: [ws, 'discussion', id],
    queryFn: () => unwrap<DiscussionView>(ratchet().discussion({ workspace: ws, id })),
  })

export const useTask = (ws: string, id: string) =>
  useQuery({ queryKey: [ws, 'task', id], queryFn: () => unwrap<TaskLedger>(ratchet().task({ workspace: ws, id })) })

export const useHistory = (ws: string, limit = 50) =>
  useQuery({
    queryKey: [ws, 'history', limit],
    queryFn: () => unwrap<Run[]>(ratchet().history({ workspace: ws, limit })),
  })

export const useRun = (ws: string, id: string) =>
  useQuery({ queryKey: [ws, 'run', id], queryFn: () => unwrap<RunDetail>(ratchet().run({ workspace: ws, id })) })

export const useWhy = (ws: string, id: string) =>
  useQuery({ queryKey: [ws, 'why', id], queryFn: () => unwrap<Provenance>(ratchet().why({ workspace: ws, id })) })

export const useOperations = (ws: string) =>
  useQuery({
    queryKey: [ws, 'operations'],
    queryFn: () => unwrap<Operation[]>(ratchet().operations({ workspace: ws })),
    refetchInterval: (query) => (query.state.data?.some((op) => op.status === 'running') ? POLL_MS : false),
  })

export const useSettings = () =>
  useQuery({ queryKey: ['settings'], queryFn: () => unwrap<Settings>(ratchet().getSettings()) })

type Starter =
  | 'startAsk'
  | 'startBuild'
  | 'startContinue'
  | 'startDiscuss'
  | 'startRoomAsk'
  | 'startRoomDecide'

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms))

/**
 * Start a long-running operation and resolve with it once settled. A
 * refusal before the start (validation, lookups) rejects; a failed
 * operation resolves with `status: 'failed'` and its `error`.
 */
export function useOperation<M extends Starter>(method: M) {
  const queries = useQueryClient()
  return useMutation({
    mutationFn: async (input: RatchetInput<M>): Promise<Operation> => {
      const start = ratchet()[method] as (input: RatchetInput<M>) => ReturnType<Window['ratchet']['startAsk']>
      const started = await unwrap<{ operation_id: string }>(start(input))
      const ws = input.workspace
      void queries.invalidateQueries({ queryKey: [ws, 'operations'] })
      for (;;) {
        const op = await unwrap<Operation>(ratchet().operation({ workspace: ws, id: started.operation_id }))
        if (op.status !== 'running') {
          await queries.invalidateQueries({ queryKey: [ws] })
          return op
        }
        await sleep(POLL_MS)
      }
    },
  })
}
