import { Link, createFileRoute } from '@tanstack/react-router'
import { MessagesSquare, Plus } from 'lucide-react'

import { Empty, ErrorBox, List, Loading, PageHeader, StateBadge, rowLink } from '@/components/common'
import { useStart } from '@/components/start'
import { Button } from '@/components/ui/button'
import { useDiscussions } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/discussions/')({ component: Discussions })

function Discussions() {
  const { ws } = Route.useParams()
  const discussions = useDiscussions(ws)
  const { start, ready } = useStart()
  if (discussions.isPending) return <Loading />
  if (discussions.isError) return <ErrorBox error={discussions.error} />
  return (
    <div className="flex max-w-5xl flex-col gap-5">
      <PageHeader
        title="Discussions"
        meta="Agents debate one topic in rounds, within a fixed budget. The most recent are listed."
        actions={
          <Button variant="primary" disabled={!ready} onClick={() => start('discuss')}>
            <Plus size={14} aria-hidden /> Start discussion
          </Button>
        }
      />
      {discussions.data.length === 0 ? (
        <Empty icon={MessagesSquare} title="No discussions yet">
          Start one when you want several agents to argue a question out before you decide.
        </Empty>
      ) : (
        <List>
          {discussions.data.map((view) => (
            <li key={view.execution_id}>
              <Link to="/w/$ws/discussions/$id" params={{ ws, id: view.execution_id ?? '' }} className={rowLink}>
                <span className="min-w-0 flex-1 truncate font-medium">{view.topic}</span>
                {view.protocol && (
                  <span className="text-[12px] text-muted" title={`${view.protocol.name} v${view.protocol.version}`}>
                    {view.protocol.name}
                  </span>
                )}
                {view.progress && (
                  <span className="w-28 text-right text-[12px] text-muted tabular-nums">
                    {view.progress.completed_stages} of {view.progress.total_stages} stages
                  </span>
                )}
                <span className="flex w-24 justify-end">
                  <StateBadge state={view.escalation ? 'escalated' : (view.progress?.status ?? 'unknown')} />
                </span>
              </Link>
            </li>
          ))}
        </List>
      )}
    </div>
  )
}
