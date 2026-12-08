// The ledger dumps the endpoints return (ratchet_domain::dump and the R8.2
// documents). The ratchet-api DTOs are generated in src/shared/api.

export type { AskReport } from '../../../shared/api/AskReport'
export type { BuildReport } from '../../../shared/api/BuildReport'
export type { AgentRow } from '../../../shared/api/AgentRow'
export type { StatusReport } from '../../../shared/api/StatusReport'

export const TASK_STATES = [
  'created',
  'context_ready',
  'plan_ready',
  'implementing',
  'implemented',
  'verifying',
  'reviewing',
  'approval_required',
  'done',
] as const

export interface Task {
  id: string
  title: string
  state: string
  room_id: string | null
  workspace_id: string
  created_at: string
  updated_at: string
}

export interface Run {
  id: string
  task_id: string | null
  agent: string
  role: string
  model: string | null
  status: string
  input_size: number | null
  output_size: number | null
  backend: string | null
  started_at: string
  ended_at: string | null
}

export interface Message {
  id: string
  sender: string
  recipient: string
  type: string
  content: string
  room_id: string | null
  task_id: string | null
  reply_to_id: string | null
  created_at: string
}

export interface Artifact {
  id: string
  task_id: string | null
  room_id: string | null
  run_id: string | null
  kind: string
  content: string | null
  content_ref: string | null
  created_at: string
}

export interface Evidence {
  id: string
  kind: string
  run_id: string | null
  artifact_id: string | null
  produced_by: string
  created_at: string
}

export interface Approval {
  id: string
  action: string
  requested_by: string
  reason: string | null
  status: string
  decided_by: string | null
  decided_at: string | null
  created_at: string
}

export interface LedgerEvent {
  sequence: number
  type: string
  task_id: string | null
  room_id: string | null
  sender: string | null
  recipient: string | null
  content: string
  references: string[]
  created_at: string
}

export interface Workspace {
  id: string
  name: string
  path: string
  active_room_id: string | null
}

export interface Status {
  workspace: Workspace
  tasks: Task[]
}

export interface Room {
  id: string
  name: string
  status: 'open' | 'closed'
  members: { agent: string; role: string; model?: string }[]
  active_task_id: string | null
  created_at: string
  closed_at: string | null
}

export interface RoomState {
  room: Room
  current: boolean
}

export interface FeedEntry {
  at: string
  sequence: number
  origin: string
  source: string
  kind: string
  sender: string | null
  recipient: string | null
  text: string
  references: string[]
  entry_id: string
  reply_to_id: string | null
}

export interface Decision {
  id: string
  statement: string
  rationale: string | null
  status: string
  proposed_by: string | null
  accepted_by: string | null
  room_id: string | null
  task_id: string | null
  created_at: string
}

export interface Finding {
  id: string
  severity: string
  title: string
  description: string
  requested_change: string | null
  review_artifact_id: string
  task_id: string | null
}

export interface RoomGraph {
  room: Room
  plans: {
    task_id: string
    nodes: {
      plan: Artifact
      edge: string
      freeze_record_id: string | null
      frozen_by: string | null
      supersedes_plan_artifact_id: string | null
    }[]
  }[]
  decisions: { decision: Decision; source_reply: Message; superseded_by: string | null }[]
  findings: { finding: Finding; review_artifact: Artifact; review_run: Run }[]
}

export interface TaskLedger {
  task: Task
  edges: { to: string; missing: string[] }[]
  last_transition: Transition | null
  transitions: Transition[]
  evidence: Evidence[]
  approvals: Approval[]
  artifacts: Artifact[]
}

export interface Transition {
  from: string
  to: string
  sequence: number | null
  at: string
}

export interface RunDetail {
  run: Run
  artifacts: Artifact[]
  events: LedgerEvent[]
}

export interface DiscussionView {
  version: string
  execution_id: string | null
  room_id: string | null
  task_id: string | null
  topic: string | null
  protocol: { name: string; version: string } | null
  progress: {
    status: string
    reason: string | null
    completed_stages: number
    total_stages: number
    stages: {
      stage: string
      occurrence: number
      status: string
      reason: string | null
      requests: { role: string; state: string; reply_id: string | null }[]
    }[]
  } | null
  outputs: { message_id: string; sender: string; type: string; content: string; stage: string }[]
  escalation: { stop_reason: string; refusal_code: string | null; next_action: string } | null
  next_action: string | null
  error: { code: string; message: string } | null
}

export interface Operation {
  operation_id: string
  kind: string
  task_id: string | null
  status: 'running' | 'succeeded' | 'failed'
  result: unknown
  error: { status: number; code: string; message: string } | null
}

/** `ratchet.decision.provenance.v1`, the parts the `why` screen shows. */
export interface Provenance {
  version: string
  decision: Decision
  exchange: {
    proposal_message_id: string | null
    reply_message_id: string | null
    proposal_text: string | null
    reply_text: string | null
  } | null
  graph: {
    nodes: Record<string, { provenance_ref: string; summary: string; source: string }[]>
    edges: { from: string; to: string; relation: string }[]
    gaps: string[]
  }
  supersession: { predecessor_id: string | null; successor_id: string | null }
  gaps: string[]
}
