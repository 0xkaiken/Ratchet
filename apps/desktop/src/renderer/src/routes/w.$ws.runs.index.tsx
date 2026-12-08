import { Link, createFileRoute } from '@tanstack/react-router'
import { History } from 'lucide-react'

import { Empty, ErrorBox, Loading, PageHeader, RoleOrb, StateBadge, When, inlineLink } from '@/components/common'
import { Table, Td, Th } from '@/components/ui/table'
import { humanize } from '@/lib/labels'
import { useHistory } from '@/lib/queries'
import { shortId, size } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws/runs/')({ component: Runs })

function Runs() {
  const { ws } = Route.useParams()
  const history = useHistory(ws)
  if (history.isPending) return <Loading />
  if (history.isError) return <ErrorBox error={history.error} />
  return (
    <div className="flex max-w-6xl flex-col gap-6">
      <PageHeader
        title="Runs"
        meta="Every time an agent was called, newest first. The 50 most recent are listed."
      />
      {history.data.length === 0 ? (
        <Empty icon={History} title="No runs yet">
          A run is one call to one agent. Asking, building and discussing all leave runs here.
        </Empty>
      ) : (
        <Table>
          <thead>
            <tr>
              <Th>Agent</Th>
              <Th>Role</Th>
              <Th>Status</Th>
              <Th>Sent</Th>
              <Th>Received</Th>
              <Th>Task</Th>
              <Th className="text-right">Started</Th>
            </tr>
          </thead>
          <tbody>
            {history.data.map((run) => (
              <tr key={run.id} className="border-t border-border transition-colors duration-140 hover:bg-subtle/60">
                <Td>
                  <Link
                    to="/w/$ws/runs/$run"
                    params={{ ws, run: run.id }}
                    className="inline-flex items-center gap-2 font-medium text-foreground hover:underline"
                    title={run.id}
                  >
                    <RoleOrb name={run.agent} size="sm" />
                    <span>{run.agent}</span>
                  </Link>
                </Td>
                <Td className="text-muted" title={run.role}>
                  {humanize(run.role)}
                </Td>
                <Td>
                  <StateBadge state={run.status} />
                </Td>
                <Td className="font-mono text-[12px] text-muted tabular-nums">{size(run.input_size)}</Td>
                <Td className="font-mono text-[12px] text-muted tabular-nums">{size(run.output_size)}</Td>
                <Td>
                  {run.task_id ? (
                    <Link
                      to="/w/$ws/tasks/$task"
                      params={{ ws, task: run.task_id }}
                      className={inlineLink}
                      title={run.task_id}
                    >
                      <span className="font-mono text-[12px]">{shortId(run.task_id)}</span>
                    </Link>
                  ) : (
                    <span className="text-faint">none</span>
                  )}
                </Td>
                <Td className="text-right">
                  <When at={run.started_at} />
                </Td>
              </tr>
            ))}
          </tbody>
        </Table>
      )}
    </div>
  )
}
