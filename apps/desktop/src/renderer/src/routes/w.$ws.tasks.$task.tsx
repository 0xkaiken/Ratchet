import { Link, createFileRoute } from '@tanstack/react-router'
import { useState } from 'react'
import { z } from 'zod'

import { ApproveDialog, ContinueDialog } from '@/components/actions'
import { Empty, ErrorBox, Id, List, Loading, PageHeader, Section, StateBadge, When } from '@/components/common'
import { StateRail } from '@/components/state-rail'
import { Button } from '@/components/ui/button'
import { useTask } from '@/lib/queries'
import { ArtifactBody } from '@/components/artifact'
import type { Artifact, TaskLedger } from '@/lib/types'
import { cn } from '@/lib/utils'

const TABS = ['timeline', 'artifacts', 'evidence', 'approvals'] as const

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
  const { task, edges, transitions } = ledger.data
  const done = task.state === 'done'
  return (
    <div className="flex max-w-6xl flex-col gap-5">
      <PageHeader
        title={task.title}
        meta={
          <>
            task <Id id={task.id} /> <StateBadge state={task.state} />
            {task.room_id && (
              <Link to="/w/$ws/rooms/$room" params={{ ws, room: task.room_id }} className="hover:underline">
                Room-bound
              </Link>
            )}
          </>
        }
        actions={
          <>
            {!done && task.state !== 'approval_required' && (
              <Button onClick={() => setDialog('continue')}>Continue</Button>
            )}
            {task.state === 'approval_required' && (
              <Button variant="primary" onClick={() => setDialog('approve')}>
                Approve…
              </Button>
            )}
          </>
        }
      />
      <StateRail state={task.state} transitions={transitions} />
      {edges.length > 0 && (
        <Section title="Next edges">
          <ul className="flex flex-col gap-1">
            {edges.map((edge) => (
              <li key={edge.to} className="flex flex-wrap items-center gap-2">
                <span className="text-muted">→</span> <StateBadge state={edge.to} tone="neutral" />
                {edge.missing.length === 0 ? (
                  <span className="text-done">evidence complete</span>
                ) : (
                  edge.missing.map((kind) => (
                    <span key={kind} className="rounded border border-attention px-1 font-mono text-attention">
                      missing {kind}
                    </span>
                  ))
                )}
              </li>
            ))}
          </ul>
        </Section>
      )}
      <nav className="flex gap-1 border-b border-border" aria-label="Task sections">
        {TABS.map((name) => (
          <Link
            key={name}
            to="/w/$ws/tasks/$task"
            params={{ ws, task: id }}
            search={{ tab: name }}
            className={cn(
              '-mb-px border-b-2 px-3 py-1.5 capitalize',
              tab === name ? 'border-accent font-medium' : 'border-transparent text-muted hover:text-foreground',
            )}
          >
            {name}
          </Link>
        ))}
      </nav>
      {tab === 'timeline' && <Timeline ledger={ledger.data} ws={ws} />}
      {tab === 'artifacts' && <Artifacts artifacts={ledger.data.artifacts} />}
      {tab === 'evidence' && <EvidenceList ledger={ledger.data} ws={ws} />}
      {tab === 'approvals' && <Approvals ledger={ledger.data} />}

      <ContinueDialog ws={ws} taskId={task.id} open={dialog === 'continue'} onClose={() => setDialog(null)} />
      <ApproveDialog ws={ws} task={task} open={dialog === 'approve'} onClose={() => setDialog(null)} />
    </div>
  )
}

/** Transitions, evidence and artifacts interleaved by time. */
function Timeline({ ledger, ws }: { ledger: TaskLedger; ws: string }) {
  const rows = [
    ...ledger.transitions.map((t) => ({
      at: t.at,
      key: `t${t.sequence}`,
      node: (
        <>
          <span className="w-28 text-muted">transition</span>
          <StateBadge state={t.from} tone="neutral" /> → <StateBadge state={t.to} />
        </>
      ),
    })),
    ...ledger.evidence.map((e) => ({
      at: e.created_at,
      key: e.id,
      node: (
        <>
          <span className="w-28 text-muted">evidence</span>
          <span className="font-mono">{e.kind}</span>
          <span className="text-muted">by {e.produced_by}</span>
          {e.run_id && <RunLink ws={ws} id={e.run_id} />}
        </>
      ),
    })),
    ...ledger.artifacts.map((a) => ({
      at: a.created_at,
      key: a.id,
      node: (
        <>
          <span className="w-28 text-muted">artifact</span>
          <span className="font-mono">{a.kind}</span>
          <Id id={a.id} />
          {a.run_id && <RunLink ws={ws} id={a.run_id} />}
        </>
      ),
    })),
  ].sort((a, b) => a.at.localeCompare(b.at))
  if (rows.length === 0) return <Empty>Nothing recorded yet.</Empty>
  return (
    <List>
      {rows.map((row) => (
        <li key={row.key} className="flex min-h-9 flex-wrap items-center gap-2 px-3 py-1">
          {row.node}
          <span className="ml-auto">
            <When at={row.at} />
          </span>
        </li>
      ))}
    </List>
  )
}

const RunLink = ({ ws, id }: { ws: string; id: string }) => (
  <Link to="/w/$ws/runs/$run" params={{ ws, run: id }} className="font-mono text-accent hover:underline">
    run {id.slice(0, 8)}
  </Link>
)

function Artifacts({ artifacts }: { artifacts: Artifact[] }) {
  const [open, setOpen] = useState<string | null>(artifacts.at(-1)?.id ?? null)
  if (artifacts.length === 0) return <Empty>No artifacts.</Empty>
  return (
    <div className="grid grid-cols-[260px_1fr] gap-4">
      <List>
        {artifacts.map((a) => (
          <li key={a.id}>
            <button
              type="button"
              onClick={() => setOpen(a.id)}
              className={cn('flex w-full items-center gap-2 px-3 py-1.5 text-left', open === a.id && 'bg-background')}
            >
              <span className="flex-1 truncate font-mono">{a.kind}</span>
              <span className="font-mono text-muted">{a.id.slice(0, 8)}</span>
            </button>
          </li>
        ))}
      </List>
      <ArtifactBody artifact={artifacts.find((a) => a.id === open) ?? null} />
    </div>
  )
}

function EvidenceList({ ledger, ws }: { ledger: TaskLedger; ws: string }) {
  if (ledger.evidence.length === 0) return <Empty>No evidence recorded.</Empty>
  return (
    <List>
      {ledger.evidence.map((e) => (
        <li key={e.id} className="flex h-9 items-center gap-3 px-3">
          <span className="font-mono">{e.kind}</span>
          <span className="text-muted">by {e.produced_by}</span>
          {e.run_id && <RunLink ws={ws} id={e.run_id} />}
          <span className="ml-auto">
            <When at={e.created_at} />
          </span>
        </li>
      ))}
    </List>
  )
}

function Approvals({ ledger }: { ledger: TaskLedger }) {
  if (ledger.approvals.length === 0) return <Empty>No approvals recorded.</Empty>
  return (
    <List>
      {ledger.approvals.map((a) => (
        <li key={a.id} className="flex h-9 items-center gap-3 px-3">
          <span className="font-mono">{a.action}</span>
          <StateBadge state={a.status} />
          <span className="text-muted">
            requested by {a.requested_by}
            {a.decided_by && `, decided by ${a.decided_by}`}
          </span>
          <span className="ml-auto">
            <When at={a.decided_at ?? a.created_at} />
          </span>
        </li>
      ))}
    </List>
  )
}
