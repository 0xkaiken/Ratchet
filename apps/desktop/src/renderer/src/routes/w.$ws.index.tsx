import { Link, createFileRoute } from '@tanstack/react-router'
import { ArrowRight, CircleCheckBig } from 'lucide-react'

import { Empty, ErrorBox, List, Loading, PageHeader, Section, StateBadge, When, inlineLink, rowLink } from '@/components/common'
import { START, useStart } from '@/components/start'
import { StateRail } from '@/components/state-rail'
import { humanize } from '@/lib/labels'
import { useDiscussions, useRooms, useStatus, useTask } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/')({ component: Overview })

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
    <div className="flex max-w-5xl flex-col gap-8">
      <PageHeader
        title={<span data-testid="workspace-name">{workspace.name}</span>}
        meta={
          <>
            <span className="truncate font-mono text-[12px]" title={workspace.path}>
              {workspace.path}
            </span>
            {current && (
              <Link to="/w/$ws/rooms/$room" params={{ ws, room: current.id }} className={inlineLink}>
                Current Room: {current.name}
              </Link>
            )}
          </>
        }
      />

      {waiting.length > 0 && (
        <div className="flex items-center gap-3 rounded-lg bg-attention/12 px-4 py-3">
          <CircleCheckBig size={18} className="shrink-0 text-attention" aria-hidden />
          <div className="min-w-0 flex-1">
            <p className="font-medium">
              {waiting.length === 1 ? '1 task is waiting for you' : `${waiting.length} tasks are waiting for you`}
            </p>
            <p className="truncate text-muted">{waiting.map((t) => t.title).join(', ')}</p>
          </div>
          <Link to="/w/$ws/approvals" params={{ ws }} className={inlineLink}>
            Review
          </Link>
        </div>
      )}

      {active && <ActiveTask ws={ws} id={active.id} />}

      <StartGrid title={fresh ? 'Start here' : 'Start something'} />

      <div className="grid grid-cols-1 gap-8 lg:grid-cols-2">
        <Section
          title="Recent tasks"
          actions={
            tasks.length > 0 && (
              <Link to="/w/$ws/tasks" params={{ ws }} className="text-[12px] text-muted hover:text-foreground">
                All tasks
              </Link>
            )
          }
        >
          {tasks.length === 0 ? (
            <Empty>No tasks yet. A build creates one.</Empty>
          ) : (
            <List>
              {tasks.slice(0, 5).map((task) => (
                <li key={task.id}>
                  <Link to="/w/$ws/tasks/$task" params={{ ws, task: task.id }} className={rowLink}>
                    <span className="min-w-0 flex-1 truncate">{task.title}</span>
                    <When at={task.updated_at} />
                    <StateBadge state={task.state} />
                  </Link>
                </li>
              ))}
            </List>
          )}
        </Section>
        <Section
          title="Recent discussions"
          actions={
            (discussions.data?.length ?? 0) > 0 && (
              <Link to="/w/$ws/discussions" params={{ ws }} className="text-[12px] text-muted hover:text-foreground">
                All discussions
              </Link>
            )
          }
        >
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
                    <span className="min-w-0 flex-1 truncate">{view.topic}</span>
                    <StateBadge state={view.escalation ? 'escalated' : (view.progress?.status ?? 'unknown')} />
                  </Link>
                </li>
              ))}
            </List>
          )}
        </Section>
      </div>
    </div>
  )
}

/** The four ways to start work, each saying what it does. */
function StartGrid({ title }: { title: string }) {
  const { start, ready } = useStart()
  return (
    <Section title={title}>
      <div className="grid grid-cols-2 gap-px overflow-hidden rounded-lg border border-border bg-border">
        {START.map(({ kind, title: name, hint, icon: Icon }) => (
          <button
            key={kind}
            type="button"
            disabled={!ready}
            onClick={() => start(kind)}
            className="group flex items-start gap-3 bg-surface px-4 py-3.5 text-left transition-colors hover:bg-subtle focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent disabled:opacity-50"
          >
            <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-subtle text-foreground transition-colors group-hover:bg-background">
              <Icon size={16} aria-hidden />
            </span>
            <span className="min-w-0 flex-1">
              <span className="block font-medium">{name}</span>
              <span className="block text-muted">{hint}</span>
            </span>
            <ArrowRight
              size={14}
              className="mt-1 shrink-0 text-faint opacity-0 transition-opacity group-hover:opacity-100"
              aria-hidden
            />
          </button>
        ))}
      </div>
    </Section>
  )
}

function ActiveTask({ ws, id }: { ws: string; id: string }) {
  const task = useTask(ws, id)
  if (!task.data) return null
  const { task: row, transitions, edges } = task.data
  const missing = [...new Set(edges.flatMap((e) => e.missing))]
  return (
    <Section title="In progress">
      <Link
        to="/w/$ws/tasks/$task"
        params={{ ws, task: row.id }}
        className="flex flex-col gap-4 rounded-lg border border-border px-4 py-3.5 transition-colors hover:border-border-strong hover:bg-subtle"
      >
        <div className="flex items-center gap-3">
          <span className="min-w-0 flex-1 truncate text-[14px] font-medium">{row.title}</span>
          <StateBadge state={row.state} />
        </div>
        <StateRail state={row.state} transitions={transitions} />
        {missing.length > 0 && (
          <p className="text-muted">
            Waiting on {missing.map((kind) => humanize(kind).toLowerCase()).join(', ')}.
          </p>
        )}
      </Link>
    </Section>
  )
}
