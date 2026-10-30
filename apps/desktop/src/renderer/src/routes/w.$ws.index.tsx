import { Link, createFileRoute } from '@tanstack/react-router'

import { Empty, ErrorBox, Id, List, Loading, PageHeader, Section, StateBadge } from '@/components/common'
import { StateRail } from '@/components/state-rail'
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
  const active = tasks.find((t) => t.state !== 'done')

  return (
    <div className="flex max-w-5xl flex-col gap-6">
      <PageHeader
        title={<span data-testid="workspace-name">{workspace.name}</span>}
        meta={
          <>
            workspace <Id id={workspace.id} />
            {current && (
              <Link
                to="/w/$ws/rooms/$room"
                params={{ ws, room: current.id }}
                className="rounded border border-border px-1.5 hover:text-foreground"
              >
                current Room: {current.name}
              </Link>
            )}
          </>
        }
      />
      {active && <ActiveTask ws={ws} id={active.id} />}
      <Section title="Recent tasks">
        {tasks.length === 0 ? (
          <Empty>No tasks yet. Start one with Build.</Empty>
        ) : (
          <List>
            {tasks.slice(0, 5).map((task) => (
              <li key={task.id}>
                <Link
                  to="/w/$ws/tasks/$task"
                  params={{ ws, task: task.id }}
                  className="flex h-8 items-center gap-3 px-3 hover:bg-background"
                >
                  <span className="font-mono text-muted">{task.id.slice(0, 8)}</span>
                  <span className="flex-1 truncate">{task.title}</span>
                  <StateBadge state={task.state} />
                </Link>
              </li>
            ))}
          </List>
        )}
      </Section>
      <Section title="Recent discussions">
        {(discussions.data?.length ?? 0) === 0 ? (
          <Empty>No discussions yet.</Empty>
        ) : (
          <List>
            {discussions.data?.map((view) => (
              <li key={view.execution_id}>
                <Link
                  to="/w/$ws/discussions/$id"
                  params={{ ws, id: view.execution_id ?? '' }}
                  className="flex h-8 items-center gap-3 px-3 hover:bg-background"
                >
                  <span className="flex-1 truncate">{view.topic}</span>
                  <span className="font-mono text-muted">{view.protocol?.name}</span>
                  <StateBadge state={view.progress?.status ?? 'unknown'} />
                </Link>
              </li>
            ))}
          </List>
        )}
      </Section>
    </div>
  )
}

function ActiveTask({ ws, id }: { ws: string; id: string }) {
  const task = useTask(ws, id)
  if (!task.data) return null
  const { task: row, transitions, edges } = task.data
  return (
    <Section title="Active task">
      <Link
        to="/w/$ws/tasks/$task"
        params={{ ws, task: row.id }}
        className="flex flex-col gap-3 rounded-md border border-border bg-surface p-3 hover:border-accent"
      >
        <div className="flex items-center gap-3">
          <span className="flex-1 font-medium">{row.title}</span>
          <StateBadge state={row.state} />
        </div>
        <StateRail state={row.state} transitions={transitions} />
        {edges.some((e) => e.missing.length > 0) && (
          <p className="text-muted">
            Waiting for:{' '}
            {[...new Set(edges.flatMap((e) => e.missing))].map((kind) => (
              <span key={kind} className="mr-1 rounded border border-attention px-1 font-mono text-attention">
                {kind}
              </span>
            ))}
          </p>
        )}
      </Link>
    </Section>
  )
}
