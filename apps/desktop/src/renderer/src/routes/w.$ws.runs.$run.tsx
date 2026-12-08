import { Link, createFileRoute } from '@tanstack/react-router'
import { useState } from 'react'

import { ArtifactBody } from '@/components/artifact'
import { Detail, Empty, ErrorBox, Id, List, Loading, PageHeader, Section, StateBadge, Text, When, inlineLink } from '@/components/common'
import { humanize } from '@/lib/labels'
import { useRun } from '@/lib/queries'
import { cn, shortId, size } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws/runs/$run')({ component: RunScreen })

function RunScreen() {
  const { ws, run: id } = Route.useParams()
  const detail = useRun(ws, id)
  const [open, setOpen] = useState<string | null>(null)
  if (detail.isPending) return <Loading />
  if (detail.isError) return <ErrorBox error={detail.error} />
  const { run, artifacts, events } = detail.data
  const shown = open ?? artifacts[0]?.id ?? null
  return (
    <div className="flex max-w-6xl flex-col gap-8">
      <PageHeader
        crumbs={[{ label: 'Runs', to: '/w/$ws/runs', params: { ws } }]}
        title={`${run.agent} as ${humanize(run.role).toLowerCase()}`}
        meta={
          <>
            <StateBadge state={run.status} />
            <Id id={run.id} />
            {run.task_id && (
              <Link to="/w/$ws/tasks/$task" params={{ ws, task: run.task_id }} className={inlineLink}>
                Task {shortId(run.task_id)}
              </Link>
            )}
          </>
        }
      />
      <dl className="grid grid-cols-3 gap-x-6 gap-y-4 border-y border-border bg-well/45 px-5 py-4 lg:grid-cols-6">
        <Detail label="Model">
          <span className="font-mono text-[12px]">{run.model ?? 'default'}</span>
        </Detail>
        <Detail label="Backend">{run.backend ? humanize(run.backend) : 'not recorded'}</Detail>
        <Detail label="Sent">
          <span className="font-mono text-[12px]">{size(run.input_size)}</span>
        </Detail>
        <Detail label="Received">
          <span className="font-mono text-[12px]">{size(run.output_size)}</span>
        </Detail>
        <Detail label="Started">
          <When at={run.started_at} className="text-[13px] text-foreground" />
        </Detail>
        <Detail label="Ended">
          <When at={run.ended_at} className="text-[13px] text-foreground" />
        </Detail>
      </dl>
      <Section title="Artifacts" count={artifacts.length}>
        {artifacts.length === 0 ? (
          <Empty>This run stored no artifacts.</Empty>
        ) : (
          <div className="grid grid-cols-[248px_minmax(0,1fr)] items-start gap-5">
            <ul className="flex flex-col gap-1">
              {artifacts.map((a) => (
                <li key={a.id}>
                  <button
                    type="button"
                    aria-current={shown === a.id}
                    className={cn(
                      'relative flex w-full items-center gap-2 px-3 py-2 text-left text-muted transition-[background-color,color] duration-140 hover:bg-foreground/[0.04] hover:text-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent',
                      shown === a.id && 'nav-item-active',
                    )}
                    onClick={() => setOpen(a.id)}
                  >
                    <span className="min-w-0 flex-1 truncate" title={a.kind}>
                      {humanize(a.kind)}
                    </span>
                    <span className="font-mono text-[11.5px] text-faint tabular-nums">{shortId(a.id)}</span>
                  </button>
                </li>
              ))}
            </ul>
            <ArtifactBody artifact={artifacts.find((a) => a.id === shown) ?? null} />
          </div>
        )}
      </Section>
      <Section title="Events" count={events.length}>
        {events.length === 0 ? (
          <Empty>This run recorded no events.</Empty>
        ) : (
          <List>
            {events.map((event) => (
              <li key={event.sequence} className="flex flex-col gap-1 px-4 py-2.5">
                <div className="flex items-center gap-2.5">
                  <span className="font-medium text-foreground" title={event.type}>
                    {humanize(event.type)}
                  </span>
                  <span className="font-mono text-[12px] text-faint tabular-nums">#{event.sequence}</span>
                  <When at={event.created_at} className="ml-auto" />
                </div>
                {event.content && <Text className="text-[12px] text-muted">{event.content}</Text>}
              </li>
            ))}
          </List>
        )}
      </Section>
    </div>
  )
}
