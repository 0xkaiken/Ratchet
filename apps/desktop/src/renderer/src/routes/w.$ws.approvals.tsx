import { Link, createFileRoute } from '@tanstack/react-router'
import { CircleCheckBig } from 'lucide-react'
import { useState } from 'react'

import { ApproveDialog } from '@/components/actions'
import { Empty, ErrorBox, List, Loading, PageHeader, When, inlineLink } from '@/components/common'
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
    <div className="flex max-w-5xl flex-col gap-6">
      <PageHeader
        title="Approvals"
        meta="Builds that passed verification and review and now need your sign-off. Oldest first."
      />
      {waiting.length === 0 ? (
        <Empty icon={CircleCheckBig} title="Nothing is waiting for approval.">
          A build stops here once it is verified and reviewed.
        </Empty>
      ) : (
        <List>
          {waiting.map((task) => (
            <li key={task.id} className="flex min-h-14 items-center gap-4 px-4 py-3">
              <span
                aria-hidden
                className="size-2 shrink-0 rounded-full bg-attention shadow-[0_0_7px_color-mix(in_srgb,var(--state-attention)_65%,transparent)]"
              />
              <div className="min-w-0 flex-1">
                <p className="truncate font-medium text-foreground">{task.title}</p>
                <p className="mt-0.5 text-[12px] text-muted">
                  Waiting since <When at={task.updated_at} />
                </p>
              </div>
              <Link
                to="/w/$ws/tasks/$task"
                params={{ ws, task: task.id }}
                search={{ tab: 'artifacts' }}
                className={inlineLink}
              >
                Review the work
              </Link>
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
