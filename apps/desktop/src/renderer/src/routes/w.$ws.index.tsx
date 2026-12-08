import { Link, createFileRoute } from '@tanstack/react-router'
import { ArrowRight, CircleCheckBig } from 'lucide-react'
import type { CSSProperties } from 'react'

import {
  Empty,
  ErrorBox,
  List,
  Loading,
  StateBadge,
  When,
  inlineLink,
  rowLink,
} from '@/components/common'
import { START, type StartKind, useStart } from '@/components/start'
import { StateRail } from '@/components/state-rail'
import { humanize } from '@/lib/labels'
import { useDiscussions, useRooms, useStatus, useTask } from '@/lib/queries'
import { cn } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws/')({ component: Overview })

const START_GLOW: Record<StartKind, { glow: string; text: string }> = {
  build: { glow: '#3b82f6', text: 'text-progress' },
  ask: { glow: '#0ea5e9', text: 'text-accent' },
  room: { glow: '#f59e0b', text: 'text-attention' },
  discuss: { glow: '#22c55e', text: 'text-done' },
}

function Overview() {
  const { ws } = Route.useParams()
  const status = useStatus(ws)
  const rooms = useRooms(ws)
  const discussions = useDiscussions(ws)
  if (status.isPending) return <Loading />
  if (status.isError) return <ErrorBox error={status.error} />
  const { workspace, tasks } = status.data
  const current = rooms.data?.find((r) => r.current)?.room
  const active = tasks.find((t) => t.state !== 'done' && t.state !== 'approval_required')
  const waiting = tasks.filter((t) => t.state === 'approval_required')
  const fresh = tasks.length === 0 && (discussions.data?.length ?? 0) === 0

  return (
    <div className="-mx-8 -my-7 flex min-h-[calc(100%+56px)] flex-col">
      {/* Band 1: Full-bleed architectural workspace masthead */}
      <header className="flex flex-col gap-2 border-b border-border px-9 pt-8 pb-7">
        <h1 className="truncate text-balance text-[28px] leading-9 font-semibold tracking-[-0.035em] text-foreground">
          <span data-testid="workspace-name">{workspace.name}</span>
        </h1>
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-muted">
          <span className="truncate font-mono text-[12px] text-faint" title={workspace.path}>
            {workspace.path}
          </span>
          {current && (
            <Link
              to="/w/$ws/rooms/$room"
              params={{ ws, room: current.id }}
              className={cn(inlineLink, 'text-[12px]')}
            >
              Current Room: {current.name}
            </Link>
          )}
        </div>
      </header>

      {/* Band 2 (optional): Full-bleed approval beam */}
      {waiting.length > 0 && (
        <div
          style={{ '--strip-glow': '#f59e0b' } as CSSProperties}
          className="plane-strip flex items-center gap-4 border-b border-border px-9 py-4"
        >
          <CircleCheckBig size={16} className="shrink-0 text-attention" aria-hidden />
          <div className="min-w-0 flex-1">
            <p className="font-medium text-foreground">
              {waiting.length === 1 ? '1 task is waiting for you' : `${waiting.length} tasks are waiting for you`}
            </p>
            <p className="truncate text-[12.5px] text-muted">{waiting.map((t) => t.title).join(', ')}</p>
          </div>
          <Link to="/w/$ws/approvals" params={{ ws }} className={cn(inlineLink, 'shrink-0')}>
            Review
          </Link>
        </div>
      )}

      {/* Band 3 (optional): Full-bleed active build telemetry strip */}
      {active && <ActiveTask ws={ws} id={active.id} />}

      {/* Band 4: Seamless 2×2 architectural Command Matrix (zero floating card boxes) */}
      <StartMatrix title={fresh ? 'Start here' : 'Start something'} />

      {/* Band 5: Full-bleed side-by-side ledger panes split by a single hairline */}
      <div className="grid flex-1 grid-cols-1 divide-y divide-border lg:grid-cols-2 lg:divide-x lg:divide-y-0">
        <section className="flex min-w-0 flex-col gap-3.5 px-9 py-7">
          <div className="flex items-center justify-between gap-3">
            <h2 className="flex items-center gap-2 text-[12px] font-medium text-muted">
              Recent tasks
              {tasks.length > 0 && <span className="font-mono text-[11px] text-faint tabular-nums">{tasks.length}</span>}
            </h2>
            {tasks.length > 0 && (
              <Link
                to="/w/$ws/tasks"
                params={{ ws }}
                className="text-[12px] text-muted transition-colors duration-140 hover:text-foreground"
              >
                All tasks
              </Link>
            )}
          </div>
          {tasks.length === 0 ? (
            <Empty>No tasks yet. A build creates one.</Empty>
          ) : (
            <List>
              {tasks.slice(0, 5).map((task) => (
                <li key={task.id}>
                  <Link to="/w/$ws/tasks/$task" params={{ ws, task: task.id }} className={rowLink}>
                    <span className="min-w-0 flex-1 truncate font-medium text-foreground">{task.title}</span>
                    <When at={task.updated_at} />
                    <StateBadge state={task.state} />
                  </Link>
                </li>
              ))}
            </List>
          )}
        </section>

        <section className="flex min-w-0 flex-col gap-3.5 px-9 py-7">
          <div className="flex items-center justify-between gap-3">
            <h2 className="flex items-center gap-2 text-[12px] font-medium text-muted">
              Recent discussions
              {(discussions.data?.length ?? 0) > 0 && (
                <span className="font-mono text-[11px] text-faint tabular-nums">{discussions.data?.length}</span>
              )}
            </h2>
            {(discussions.data?.length ?? 0) > 0 && (
              <Link
                to="/w/$ws/discussions"
                params={{ ws }}
                className="text-[12px] text-muted transition-colors duration-140 hover:text-foreground"
              >
                All discussions
              </Link>
            )}
          </div>
          {(discussions.data?.length ?? 0) === 0 ? (
            <Empty>No discussions yet.</Empty>
          ) : (
            <List>
              {discussions.data?.slice(0, 5).map((view) => (
                <li key={view.execution_id}>
                  <Link
                    to="/w/$ws/discussions/$id"
                    params={{ ws, id: view.execution_id ?? '' }}
                    className={rowLink}
                  >
                    <span className="min-w-0 flex-1 truncate font-medium text-foreground">{view.topic}</span>
                    <StateBadge state={view.escalation ? 'escalated' : (view.progress?.status ?? 'unknown')} />
                  </Link>
                </li>
              ))}
            </List>
          )}
        </section>
      </div>
    </div>
  )
}

/** Seamless hairline-ruled 2×2 architectural matrix with a central drafting crosshair. */
function StartMatrix({ title }: { title: string }) {
  const { start, ready } = useStart()
  return (
    <section className="border-b border-border">
      <div className="border-b border-border/70 px-9 py-2.5">
        <h2 className="text-[11.5px] font-medium text-faint">{title}</h2>
      </div>
      <div className="relative">
        <span
          aria-hidden
          className="crosshair pointer-events-none absolute top-1/2 left-1/2 z-10 hidden -translate-x-1/2 -translate-y-1/2 sm:block"
        />
        <div className="grid grid-cols-1 divide-y divide-border sm:grid-cols-2 sm:divide-y-0">
          {START.map(({ kind, title: name, hint, icon: Icon }, index) => {
            const theme = START_GLOW[kind]
            return (
              <button
                key={kind}
                type="button"
                disabled={!ready}
                onClick={() => start(kind)}
                style={{ '--strip-glow': theme.glow } as CSSProperties}
                className={cn(
                  'plane-strip group flex items-start gap-4 px-9 py-6 text-left focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent disabled:opacity-50',
                  index < 2 && 'sm:border-b sm:border-border',
                  index % 2 === 1 && 'sm:border-l sm:border-border',
                )}
              >
                <Icon size={17} className={cn('mt-0.5 shrink-0', theme.text)} aria-hidden />
                <span className="min-w-0 flex-1">
                  <span className="block text-[14px] font-medium tracking-[-0.01em] text-foreground">{name}</span>
                  <span className="mt-1 block text-pretty text-[12.5px] text-muted">{hint}</span>
                </span>
                <ArrowRight
                  size={14}
                  className="mt-1 shrink-0 text-faint opacity-0 transition-[opacity,transform] duration-150 group-hover:translate-x-0.5 group-hover:opacity-100"
                  aria-hidden
                />
              </button>
            )
          })}
        </div>
      </div>
    </section>
  )
}

function ActiveTask({ ws, id }: { ws: string; id: string }) {
  const task = useTask(ws, id)
  if (!task.data) return null
  const { task: row, transitions, edges } = task.data
  const missing = [...new Set(edges.flatMap((e) => e.missing))]
  return (
    <Link
      to="/w/$ws/tasks/$task"
      params={{ ws, task: row.id }}
      className="flex flex-col gap-4 border-b border-border bg-well/45 px-9 py-5 transition-colors duration-140 hover:bg-well/75"
    >
      <div className="flex items-center gap-3">
        <span className="text-[11.5px] font-medium text-faint">In progress</span>
        <span className="min-w-0 flex-1 truncate text-[14px] font-medium text-foreground">{row.title}</span>
        <StateBadge state={row.state} />
      </div>
      <StateRail state={row.state} transitions={transitions} />
      {missing.length > 0 && (
        <p className="text-[12.5px] text-muted">
          Waiting on {missing.map((kind) => humanize(kind).toLowerCase()).join(', ')}.
        </p>
      )}
    </Link>
  )
}
