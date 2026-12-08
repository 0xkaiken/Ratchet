import { Link, createFileRoute } from '@tanstack/react-router'
import { ArrowRight, CircleCheckBig, FileText, type LucideIcon, ShieldCheck } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { z } from 'zod'

import { ApproveDialog, ContinueDialog } from '@/components/actions'
import { ArtifactBody } from '@/components/artifact'
import { Empty, ErrorBox, Id, List, Loading, PageHeader, StateBadge, When, inlineLink } from '@/components/common'
import { StateRail } from '@/components/state-rail'
import { Button } from '@/components/ui/button'
import { humanize, stateLabel } from '@/lib/labels'
import { useTask } from '@/lib/queries'
import type { Artifact, TaskLedger } from '@/lib/types'
import { cn, shortId } from '@/lib/utils'

const TABS = ['timeline', 'artifacts', 'evidence', 'approvals'] as const
type Tab = (typeof TABS)[number]

const TAB_LABEL: Record<Tab, string> = {
  timeline: 'Timeline',
  artifacts: 'Artifacts',
  evidence: 'Evidence',
  approvals: 'Approval record',
}

export const Route = createFileRoute('/w/$ws/tasks/$task')({
  validateSearch: z.object({ tab: z.enum(TABS).optional() }),
  component: TaskScreen,
})

function TaskScreen() {
  const { ws, task: id } = Route.useParams()
  const { tab = 'timeline' } = Route.useSearch()
  const ledger = useTask(ws, id)
  const [dialog, setDialog] = useState<'continue' | 'approve' | null>(null)
  if (ledger.isPending) return <Loading />
  if (ledger.isError) return <ErrorBox error={ledger.error} />
  const { task, transitions, artifacts, evidence, approvals } = ledger.data
  const done = task.state === 'done'
  const counts: Record<Tab, number> = {
    timeline: transitions.length + evidence.length + artifacts.length,
    artifacts: artifacts.length,
    evidence: evidence.length,
    approvals: approvals.length,
  }
  return (
    <div className="flex max-w-6xl flex-col gap-6">
      <PageHeader
        crumbs={[{ label: 'Tasks', to: '/w/$ws/tasks', params: { ws } }]}
        title={task.title}
        meta={
          <>
            <StateBadge state={task.state} />
            <Id id={task.id} />
            <span className="text-[12px]">
              Started <When at={task.created_at} />
            </span>
            {task.room_id && (
              <Link to="/w/$ws/rooms/$room" params={{ ws, room: task.room_id }} className={inlineLink}>
                From a Room plan
              </Link>
            )}
          </>
        }
        actions={
          <>
            {!done && task.state !== 'approval_required' && (
              <Button variant="primary" onClick={() => setDialog('continue')}>
                Continue
              </Button>
            )}
            {task.state === 'approval_required' && (
              <Button variant="primary" onClick={() => setDialog('approve')}>
                Approve…
              </Button>
            )}
          </>
        }
      />

      <div className="flex flex-col gap-4 border-y border-border bg-well/45 px-5 py-4.5">
        <StateRail state={task.state} transitions={transitions} />
        <div className="border-t border-border pt-3">
          <NextStep ws={ws} ledger={ledger.data} />
        </div>
      </div>

      <div className="flex flex-col gap-4">
        <nav className="flex gap-5 border-b border-border" aria-label="Task sections">
          {TABS.map((name) => (
            <Link
              key={name}
              to="/w/$ws/tasks/$task"
              params={{ ws, task: id }}
              search={{ tab: name }}
              className={cn(
                '-mb-px flex items-center gap-1.5 border-b-2 pb-2.5 transition-colors duration-140',
                tab === name
                  ? 'border-foreground font-medium text-foreground'
                  : 'border-transparent text-muted hover:text-foreground',
              )}
            >
              {TAB_LABEL[name]}
              <span className="font-mono text-[11px] text-faint tabular-nums">
                {counts[name]}
              </span>
            </Link>
          ))}
        </nav>
        {tab === 'timeline' && <Timeline ledger={ledger.data} ws={ws} />}
        {tab === 'artifacts' && <Artifacts artifacts={artifacts} />}
        {tab === 'evidence' && <EvidenceList ledger={ledger.data} ws={ws} />}
        {tab === 'approvals' && <Approvals ledger={ledger.data} />}
      </div>

      <ContinueDialog ws={ws} taskId={task.id} open={dialog === 'continue'} onClose={() => setDialog(null)} />
      <ApproveDialog ws={ws} task={task} open={dialog === 'approve'} onClose={() => setDialog(null)} />
    </div>
  )
}

/** What this task is waiting for, in the ledger's own evidence kinds. */
function NextStep({ ws, ledger }: { ws: string; ledger: TaskLedger }) {
  const { task, edges } = ledger
  if (task.state === 'done') {
    return <p className="text-muted">Approved and done. Nothing is left to do on this task.</p>
  }
  if (task.state === 'approval_required') {
    return (
      <p>
        <span className="font-medium text-foreground">Waiting for your approval.</span>{' '}
        <span className="text-muted">Verification and review are recorded. </span>
        <Link to="/w/$ws/tasks/$task" params={{ ws, task: task.id }} search={{ tab: 'artifacts' }} className={inlineLink}>
          Review the work
        </Link>
      </p>
    )
  }
  if (edges.length === 0) return <p className="text-muted">No next step is recorded for this state.</p>
  return (
    <ul className="flex flex-col gap-1.5">
      {edges.map((edge) => (
        <li key={edge.to} className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <span className="text-faint">Next:</span>
          <span className="font-medium text-foreground" title={edge.to}>
            {stateLabel(edge.to)}
          </span>
          {edge.missing.length === 0 ? (
            <span className="text-done">Ready. Press Continue.</span>
          ) : (
            <>
              <span className="text-muted">needs</span>
              {edge.missing.map((kind) => (
                <span
                  key={kind}
                  title={kind}
                  className="rounded-full border border-attention/30 bg-attention/12 px-2 py-0.5 text-[11.5px] font-medium text-attention"
                >
                  {humanize(kind)}
                </span>
              ))}
            </>
          )}
        </li>
      ))}
    </ul>
  )
}

interface TimelineRow {
  at: string
  key: string
  icon: LucideIcon
  tone: string
  node: ReactNode
}

/** Transitions, evidence and artifacts interleaved by time. */
function Timeline({ ledger, ws }: { ledger: TaskLedger; ws: string }) {
  const rows: TimelineRow[] = [
    ...ledger.transitions.map((t) => ({
      at: t.at,
      key: `t${t.sequence}:${t.to}`,
      icon: t.to === 'done' ? CircleCheckBig : ArrowRight,
      tone: 'border-progress/25 bg-progress/10 text-progress',
      node: (
        <span title={`${t.from} to ${t.to}`}>
          Moved to <span className="font-medium text-foreground">{stateLabel(t.to)}</span>
        </span>
      ),
    })),
    ...ledger.evidence.map((e) => ({
      at: e.created_at,
      key: e.id,
      icon: ShieldCheck,
      tone: 'border-done/25 bg-done/10 text-done',
      node: (
        <>
          <span title={e.kind}>
            Evidence: <span className="font-medium text-foreground">{humanize(e.kind)}</span>
          </span>
          <span className="text-muted">by {e.produced_by}</span>
          {e.run_id && <RunLink ws={ws} id={e.run_id} />}
        </>
      ),
    })),
    ...ledger.artifacts.map((a) => ({
      at: a.created_at,
      key: a.id,
      icon: FileText,
      tone: 'border-border bg-well text-muted',
      node: (
        <>
          <span title={a.kind}>
            Artifact: <span className="font-medium text-foreground">{humanize(a.kind)}</span>
          </span>
          <Id id={a.id} />
          {a.run_id && <RunLink ws={ws} id={a.run_id} />}
        </>
      ),
    })),
  ].sort((a, b) => a.at.localeCompare(b.at))
  if (rows.length === 0) return <Empty>Nothing recorded yet.</Empty>
  return (
    <ol className="flex flex-col">
      {rows.map((row, index) => (
        <li key={row.key} className="relative flex items-center gap-3.5 py-2">
          {index < rows.length - 1 && (
            <span className="absolute top-8 bottom-[-8px] left-3 w-px bg-border" aria-hidden />
          )}
          <span className={cn('z-0 flex size-6 shrink-0 items-center justify-center rounded-full border', row.tone)}>
            <row.icon size={12} aria-hidden />
          </span>
          <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2.5 gap-y-0.5 text-muted">{row.node}</span>
          <When at={row.at} />
        </li>
      ))}
    </ol>
  )
}

const RunLink = ({ ws, id }: { ws: string; id: string }) => (
  <Link to="/w/$ws/runs/$run" params={{ ws, run: id }} className={cn(inlineLink, 'text-[12px]')} title={id}>
    Run {shortId(id)}
  </Link>
)

function Artifacts({ artifacts }: { artifacts: Artifact[] }) {
  const [open, setOpen] = useState<string | null>(artifacts.at(-1)?.id ?? null)
  if (artifacts.length === 0) {
    return (
      <Empty icon={FileText} title="No artifacts yet">
        Plans, diffs, verification reports and reviews appear here as the build produces them.
      </Empty>
    )
  }
  return (
    <div className="grid grid-cols-[248px_minmax(0,1fr)] items-start gap-5">
      <ul className="flex flex-col gap-1">
        {artifacts.map((a) => (
          <li key={a.id}>
            <button
              type="button"
              onClick={() => setOpen(a.id)}
              aria-current={open === a.id}
              className={cn(
                'relative flex w-full items-center gap-2 px-3 py-2 text-left text-muted transition-[background-color,color] duration-140 hover:bg-foreground/[0.04] hover:text-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent',
                open === a.id && 'nav-item-active',
              )}
            >
              <span className="min-w-0 flex-1 truncate" title={a.kind}>
                {humanize(a.kind)}
              </span>
              <span className="font-mono text-[11.5px] text-faint tabular-nums">{shortId(a.id)}</span>
            </button>
          </li>
        ))}
      </ul>
      <ArtifactBody artifact={artifacts.find((a) => a.id === open) ?? null} />
    </div>
  )
}

function EvidenceList({ ledger, ws }: { ledger: TaskLedger; ws: string }) {
  if (ledger.evidence.length === 0) {
    return (
      <Empty icon={ShieldCheck} title="No evidence yet">
        Each step records evidence. A task only moves forward once the evidence its next state needs exists.
      </Empty>
    )
  }
  return (
    <List>
      {ledger.evidence.map((e) => (
        <li key={e.id} className="flex min-h-11 items-center gap-3 px-4 py-2">
          <span className="font-medium text-foreground" title={e.kind}>
            {humanize(e.kind)}
          </span>
          <span className="text-muted">by {e.produced_by}</span>
          {e.run_id && <RunLink ws={ws} id={e.run_id} />}
          <When at={e.created_at} className="ml-auto" />
        </li>
      ))}
    </List>
  )
}

function Approvals({ ledger }: { ledger: TaskLedger }) {
  if (ledger.approvals.length === 0) {
    return (
      <Empty icon={CircleCheckBig} title="No approval recorded">
        Once someone approves this task, who did it and when shows here.
      </Empty>
    )
  }
  return (
    <List>
      {ledger.approvals.map((a) => (
        <li key={a.id} className="flex min-h-11 items-center gap-3 px-4 py-2">
          <span className="font-medium text-foreground" title={a.action}>
            {humanize(a.action)}
          </span>
          <StateBadge state={a.status} />
          <span className="min-w-0 truncate text-muted">
            Requested by {a.requested_by}
            {a.decided_by && `, decided by ${a.decided_by}`}
          </span>
          <When at={a.decided_at ?? a.created_at} className="ml-auto" />
        </li>
      ))}
    </List>
  )
}
