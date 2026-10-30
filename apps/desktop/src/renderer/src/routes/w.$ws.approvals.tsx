import { Link, createFileRoute } from '@tanstack/react-router'
import { useState } from 'react'

import { ApproveDialog } from '@/components/actions'
import { Empty, ErrorBox, List, Loading, PageHeader, When } from '@/components/common'
import { Button } from '@/components/ui/button'
import { useStatus } from '@/lib/queries'
import type { Task } from '@/lib/types'

export const Route = createFileRoute('/w/$ws/approvals')({ component: ApprovalInbox })

function ApprovalInbox() {
  const { ws } = Route.useParams()
  const status = useStatus(ws)
  const [approving, setApproving] = useState<Task | null>(null)
  if (status.isPending) return <Loading />
  if (status.isError) return <ErrorBox error={status.error} />
  const waiting = status.data.tasks
    .filter((t) => t.state === 'approval_required')
    .sort((a, b) => a.updated_at.localeCompare(b.updated_at))
  return (
    <div className="flex max-w-5xl flex-col gap-4">
      <PageHeader title="Approvals" meta="Tasks waiting for the human approval that closes them, oldest first." />
      {waiting.length === 0 ? (
        <Empty>Nothing is waiting for approval.</Empty>
      ) : (
        <List>
          {waiting.map((task) => (
            <li key={task.id} className="flex h-10 items-center gap-3 px-3">
              <Link
                to="/w/$ws/tasks/$task"
                params={{ ws, task: task.id }}
                search={{ tab: 'artifacts' }}
                className="flex-1 truncate hover:underline"
              >
                {task.title}
              </Link>
              <When at={task.updated_at} />
              <Button size="sm" variant="primary" onClick={() => setApproving(task)}>
                Approve…
              </Button>
            </li>
          ))}
        </List>
      )}
      {approving && <ApproveDialog ws={ws} task={approving} open onClose={() => setApproving(null)} />}
    </div>
  )
}
