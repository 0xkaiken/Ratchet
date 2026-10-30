import { Link, createFileRoute } from '@tanstack/react-router'
import { useState } from 'react'

import { ArtifactBody } from '@/components/artifact'
import { Empty, ErrorBox, Id, List, Loading, PageHeader, Section, StateBadge, Text, When } from '@/components/common'
import { useRun } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/runs/$run')({ component: RunScreen })

function RunScreen() {
  const { ws, run: id } = Route.useParams()
  const detail = useRun(ws, id)
  const [open, setOpen] = useState<string | null>(null)
  if (detail.isPending) return <Loading />
  if (detail.isError) return <ErrorBox error={detail.error} />
  const { run, artifacts, events } = detail.data
  return (
    <div className="flex max-w-6xl flex-col gap-6">
      <PageHeader
        title={`${run.agent} · ${run.role}`}
        meta={
          <>
            run <Id id={run.id} /> <StateBadge state={run.status} />
            {run.task_id && (
              <Link to="/w/$ws/tasks/$task" params={{ ws, task: run.task_id }} className="hover:underline">
                task {run.task_id.slice(0, 8)}
              </Link>
            )}
          </>
        }
      />
      <dl className="grid grid-cols-[140px_1fr] gap-x-3 gap-y-1">
        <dt className="text-muted">model</dt>
        <dd className="font-mono">{run.model ?? 'default'}</dd>
        <dt className="text-muted">backend</dt>
        <dd className="font-mono">{run.backend ?? '—'}</dd>
        <dt className="text-muted">sizes</dt>
        <dd className="font-mono">
          in {run.input_size ?? '—'} · out {run.output_size ?? '—'}
        </dd>
        <dt className="text-muted">started · ended</dt>
        <dd>
          <When at={run.started_at} /> · <When at={run.ended_at} />
        </dd>
      </dl>
      <Section title="Artifacts">
        {artifacts.length === 0 ? (
          <Empty>No artifacts.</Empty>
        ) : (
          <>
            <List>
              {artifacts.map((a) => (
                <li key={a.id}>
                  <button
                    type="button"
                    className="flex w-full items-center gap-2 px-3 py-1.5 text-left hover:bg-background"
                    onClick={() => setOpen(open === a.id ? null : a.id)}
                  >
                    <span className="flex-1 font-mono">{a.kind}</span>
                    <span className="font-mono text-muted">{a.id.slice(0, 8)}</span>
                  </button>
                </li>
              ))}
            </List>
            {open && <ArtifactBody artifact={artifacts.find((a) => a.id === open) ?? null} />}
          </>
        )}
      </Section>
      <Section title="Events">
        {events.length === 0 ? (
          <Empty>No events.</Empty>
        ) : (
          <List>
            {events.map((event) => (
              <li key={event.sequence} className="flex flex-col gap-0.5 px-3 py-1.5">
                <div className="flex items-center gap-2 text-[12px] text-muted">
                  <span className="font-mono">#{event.sequence}</span>
                  <span className="font-mono text-foreground">{event.type}</span>
                  <span className="ml-auto">
                    <When at={event.created_at} />
                  </span>
                </div>
                {event.content && <Text className="text-[12px]">{event.content}</Text>}
              </li>
            ))}
          </List>
        )}
      </Section>
    </div>
  )
}
