import { Link, createFileRoute } from '@tanstack/react-router'
import { useState } from 'react'

import { Empty, ErrorBox, List, Loading, PageHeader, StateBadge, When } from '@/components/common'
import { Select } from '@/components/ui/field'
import { useStatus } from '@/lib/queries'
import { TASK_STATES } from '@/lib/types'

export const Route = createFileRoute('/w/$ws/tasks/')({ component: Tasks })

function Tasks() {
  const { ws } = Route.useParams()
  const status = useStatus(ws)
  const [state, setState] = useState('')
  if (status.isPending) return <Loading />
  if (status.isError) return <ErrorBox error={status.error} />
  const tasks = status.data.tasks.filter((t) => !state || t.state === state)
  return (
    <div className="flex max-w-5xl flex-col gap-4">
      <PageHeader
        title="Tasks"
        meta="The 20 most recent tasks, as `relay status` lists them."
        actions={
          <Select value={state} onChange={(e) => setState(e.target.value)} aria-label="Filter by state">
            <option value="">every state</option>
            {TASK_STATES.map((s) => (
              <option key={s}>{s}</option>
            ))}
          </Select>
        }
      />
      {tasks.length === 0 ? (
        <Empty>No tasks{state ? ` in ${state}` : ''}.</Empty>
      ) : (
        <List>
          {tasks.map((task) => (
            <li key={task.id}>
              <Link
                to="/w/$ws/tasks/$task"
                params={{ ws, task: task.id }}
                className="flex h-9 items-center gap-3 px-3 hover:bg-background"
              >
                <span className="font-mono text-muted">{task.id.slice(0, 8)}</span>
                <span className="flex-1 truncate">{task.title}</span>
                <When at={task.created_at} />
                <StateBadge state={task.state} />
              </Link>
            </li>
          ))}
        </List>
      )}
    </div>
  )
}
