import { Link, createFileRoute } from '@tanstack/react-router'

import { Empty, ErrorBox, Loading, PageHeader, StateBadge, When } from '@/components/common'
import { useHistory } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/runs/')({ component: Runs })

function Runs() {
  const { ws } = Route.useParams()
  const history = useHistory(ws)
  if (history.isPending) return <Loading />
  if (history.isError) return <ErrorBox error={history.error} />
  return (
    <div className="flex max-w-6xl flex-col gap-4">
      <PageHeader title="Runs" meta="The 50 most recent runs, newest first (`relay history`)." />
      {history.data.length === 0 ? (
        <Empty>No runs yet.</Empty>
      ) : (
        <table className="w-full border-collapse overflow-hidden rounded-md border border-border bg-surface">
          <thead className="text-left text-muted">
            <tr className="border-b border-border">
              {['started', 'run', 'agent', 'role', 'status', 'in / out', 'task'].map((h) => (
                <th key={h} className="px-3 py-1.5 font-medium">
                  {h}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {history.data.map((run) => (
              <tr key={run.id} className="h-9 border-b border-border last:border-0">
                <td className="px-3">
                  <When at={run.started_at} />
                </td>
                <td className="px-3">
                  <Link to="/w/$ws/runs/$run" params={{ ws, run: run.id }} className="font-mono text-accent hover:underline">
                    {run.id.slice(0, 8)}
                  </Link>
                </td>
                <td className="px-3">{run.agent}</td>
                <td className="px-3 font-mono">{run.role}</td>
                <td className="px-3">
                  <StateBadge state={run.status} />
                </td>
                <td className="px-3 font-mono text-muted">
                  {run.input_size ?? '—'} / {run.output_size ?? '—'}
                </td>
                <td className="px-3">
                  {run.task_id && (
                    <Link
                      to="/w/$ws/tasks/$task"
                      params={{ ws, task: run.task_id }}
                      className="font-mono text-accent hover:underline"
                    >
                      {run.task_id.slice(0, 8)}
                    </Link>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  )
}
