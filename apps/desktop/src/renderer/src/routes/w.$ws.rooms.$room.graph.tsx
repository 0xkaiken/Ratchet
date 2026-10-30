import { Link, createFileRoute } from '@tanstack/react-router'

import { Empty, ErrorBox, Id, Loading, PageHeader, Section, StateBadge, Text } from '@/components/common'
import { useRoomGraph } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/rooms/$room/graph')({ component: RoomGraphScreen })

/** `relay.room.graph.v1` as indented lists (design §4: no free canvas). */
function RoomGraphScreen() {
  const { ws, room: id } = Route.useParams()
  const graph = useRoomGraph(ws, id)
  if (graph.isPending) return <Loading />
  if (graph.isError) return <ErrorBox error={graph.error} />
  const { room, plans, decisions, findings } = graph.data
  return (
    <div className="flex max-w-5xl flex-col gap-6">
      <PageHeader
        title={`${room.name} · graph`}
        meta={
          <Link to="/w/$ws/rooms/$room" params={{ ws, room: id }} className="hover:underline">
            back to the Room
          </Link>
        }
      />
      <Section title="Plan chains">
        {plans.length === 0 ? (
          <Empty>No frozen plans.</Empty>
        ) : (
          plans.map((chain) => (
            <div key={chain.task_id} className="rounded-md border border-border bg-surface p-3">
              <Link
                to="/w/$ws/tasks/$task"
                params={{ ws, task: chain.task_id }}
                className="font-mono text-accent hover:underline"
              >
                task {chain.task_id.slice(0, 8)}
              </Link>
              <ol className="mt-2 flex flex-col gap-1 border-l border-border pl-4">
                {chain.nodes.map((node) => (
                  <li key={node.plan.id} className="flex flex-wrap items-center gap-2">
                    <StateBadge state={node.edge} tone="neutral" /> plan <Id id={node.plan.id} />
                    {node.frozen_by && <span className="text-muted">frozen by {node.frozen_by}</span>}
                    {node.supersedes_plan_artifact_id && (
                      <span className="text-muted">supersedes {node.supersedes_plan_artifact_id.slice(0, 8)}</span>
                    )}
                  </li>
                ))}
              </ol>
            </div>
          ))
        )}
      </Section>
      <Section title="Decisions">
        {decisions.length === 0 ? (
          <Empty>No canonical decisions.</Empty>
        ) : (
          <ul className="flex flex-col gap-2">
            {decisions.map(({ decision, superseded_by }) => (
              <li key={decision.id} className="rounded-md border border-border bg-surface p-3">
                <div className="flex items-center gap-2">
                  <Link
                    to="/w/$ws/decisions/$id"
                    params={{ ws, id: decision.id }}
                    className="font-mono text-accent hover:underline"
                  >
                    {decision.id.slice(0, 8)}
                  </Link>
                  <StateBadge state={decision.status} />
                  {superseded_by && <span className="text-muted">superseded by {superseded_by.slice(0, 8)}</span>}
                </div>
                <Text className="mt-1">{decision.statement}</Text>
              </li>
            ))}
          </ul>
        )}
      </Section>
      <Section title="Findings">
        {findings.length === 0 ? (
          <Empty>No review findings.</Empty>
        ) : (
          <ul className="flex flex-col gap-2">
            {findings.map(({ finding, review_run }) => (
              <li key={finding.id} className="rounded-md border border-border bg-surface p-3">
                <div className="flex items-center gap-2">
                  <StateBadge state={finding.severity} tone="attention" />
                  <span className="font-medium">{finding.title}</span>
                  <Link
                    to="/w/$ws/runs/$run"
                    params={{ ws, run: review_run.id }}
                    className="ml-auto font-mono text-accent hover:underline"
                  >
                    review run {review_run.id.slice(0, 8)}
                  </Link>
                </div>
                <Text className="mt-1 text-muted">{finding.description}</Text>
              </li>
            ))}
          </ul>
        )}
      </Section>
    </div>
  )
}
