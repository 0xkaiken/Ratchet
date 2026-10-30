import { useQuery } from '@tanstack/react-query'
import { createFileRoute } from '@tanstack/react-router'

import { relay, unwrap } from '@/lib/relay'
import { shortId } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws/')({ component: Overview })

interface Status {
  workspace: { id: string; name: string }
  tasks: { id: string; title: string; state: string }[]
}

/** R8.4 shell overview: the workspace and its recent tasks, read live. */
function Overview() {
  const { ws } = Route.useParams()
  const status = useQuery({
    queryKey: [ws, 'status'],
    queryFn: () => unwrap<Status>(relay().status({ workspace: ws })),
  })
  if (status.isPending) return <p className="text-muted">Loading…</p>
  if (status.isError)
    return (
      <p role="alert" className="font-mono text-failed">
        {status.error.message}
      </p>
    )
  const { workspace, tasks } = status.data
  return (
    <section className="flex flex-col gap-4">
      <header>
        <h1 className="text-lg font-semibold" data-testid="workspace-name">
          {workspace.name}
        </h1>
        <p className="font-mono text-muted" title={workspace.id}>
          workspace {shortId(workspace.id)}
        </p>
      </header>
      <div>
        <h2 className="mb-2 font-medium text-muted">Recent tasks</h2>
        {tasks.length === 0 ? (
          <p className="text-muted">No tasks yet.</p>
        ) : (
          <ul className="divide-y divide-border rounded-md border border-border bg-surface">
            {tasks.map((task) => (
              <li key={task.id} className="flex h-8 items-center gap-3 px-3">
                <span className="font-mono text-muted" title={task.id}>
                  {shortId(task.id)}
                </span>
                <span className="flex-1 truncate">{task.title}</span>
                <span className="rounded border border-border px-1.5 font-mono text-[12px]">{task.state}</span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  )
}
