import { Link, createFileRoute } from '@tanstack/react-router'
import { Hammer, ListChecks } from 'lucide-react'
import { useState } from 'react'

import { Empty, ErrorBox, List, Loading, PageHeader, StateBadge, When, rowLink } from '@/components/common'
import { useStart } from '@/components/start'
import { Button } from '@/components/ui/button'
import { Segmented } from '@/components/ui/segmented'
import { useStatus } from '@/lib/queries'
import type { Task } from '@/lib/types'
import { shortId } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws/tasks/')({ component: Tasks })

const FILTERS = [
  { value: 'all', label: 'All' },
  { value: 'active', label: 'In progress' },
  { value: 'approval', label: 'Needs approval' },
  { value: 'done', label: 'Done' },
] as const

type Filter = (typeof FILTERS)[number]['value']

const matches = (task: Task, filter: Filter): boolean =>
  filter === 'all' ||
  (filter === 'done' && task.state === 'done') ||
  (filter === 'approval' && task.state === 'approval_required') ||
  (filter === 'active' && task.state !== 'done' && task.state !== 'approval_required')

function Tasks() {
  const { ws } = Route.useParams()
  const status = useStatus(ws)
  const { start, ready } = useStart()
  const [filter, setFilter] = useState<Filter>('all')
  if (status.isPending) return <Loading />
  if (status.isError) return <ErrorBox error={status.error} />
  const all = status.data.tasks
  const tasks = all.filter((task) => matches(task, filter))
  return (
    <div className="flex max-w-5xl flex-col gap-6">
      <PageHeader
        title="Tasks"
        meta="Every build is a task. The 20 most recent are listed."
        actions={
          <Button variant="primary" disabled={!ready} onClick={() => start('build')}>
            <Hammer size={14} aria-hidden /> New build
          </Button>
        }
      />
      {all.length === 0 ? (
        <Empty icon={ListChecks} title="No tasks yet">
          A build turns a request into a task that is planned, implemented, verified and reviewed, then waits for
          your approval.
        </Empty>
      ) : (
        <>
          <Segmented label="Filter tasks" value={filter} onChange={setFilter} options={FILTERS} />
          {tasks.length === 0 ? (
            <Empty>No tasks match this filter.</Empty>
          ) : (
            <List>
              {tasks.map((task) => (
                <li key={task.id}>
                  <Link to="/w/$ws/tasks/$task" params={{ ws, task: task.id }} className={rowLink}>
                    <span className="min-w-0 flex-1 truncate font-medium text-foreground">{task.title}</span>
                    <span className="font-mono text-[12px] text-faint tabular-nums" title={task.id}>
                      {shortId(task.id)}
                    </span>
                    <When at={task.updated_at} className="w-24 text-right" />
                    <span className="flex w-32 justify-end">
                      <StateBadge state={task.state} />
                    </span>
                  </Link>
                </li>
              ))}
            </List>
          )}
        </>
      )}
    </div>
  )
}
