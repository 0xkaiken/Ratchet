import { Link, createFileRoute } from '@tanstack/react-router'
import { useState } from 'react'

import { DiscussDialog } from '@/components/actions'
import { Empty, ErrorBox, List, Loading, PageHeader, StateBadge } from '@/components/common'
import { Button } from '@/components/ui/button'
import { useDiscussions } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/discussions/')({ component: Discussions })

function Discussions() {
  const { ws } = Route.useParams()
  const discussions = useDiscussions(ws)
  const [starting, setStarting] = useState(false)
  if (discussions.isPending) return <Loading />
  if (discussions.isError) return <ErrorBox error={discussions.error} />
  return (
    <div className="flex max-w-5xl flex-col gap-4">
      <PageHeader
        title="Discussions"
        meta="The most recent discussions, as `relay status` lists them."
        actions={
          <Button variant="primary" onClick={() => setStarting(true)}>
            Start discussion
          </Button>
        }
      />
      {discussions.data.length === 0 ? (
        <Empty>No discussions yet.</Empty>
      ) : (
        <List>
          {discussions.data.map((view) => (
            <li key={view.execution_id}>
              <Link
                to="/w/$ws/discussions/$id"
                params={{ ws, id: view.execution_id ?? '' }}
                className="flex h-9 items-center gap-3 px-3 hover:bg-background"
              >
                <span className="flex-1 truncate">{view.topic}</span>
                <span className="font-mono text-muted">
                  {view.protocol?.name} v{view.protocol?.version}
                </span>
                {view.progress && (
                  <span className="text-muted">
                    {view.progress.completed_stages}/{view.progress.total_stages} stages
                  </span>
                )}
                <StateBadge state={view.escalation ? 'escalated' : (view.progress?.status ?? 'unknown')} />
              </Link>
            </li>
          ))}
        </List>
      )}
      <DiscussDialog ws={ws} open={starting} onClose={() => setStarting(false)} />
    </div>
  )
}
