import { Link, createFileRoute } from '@tanstack/react-router'

import { Empty, ErrorBox, Id, List, Loading, PageHeader, Section, StateBadge, Text, inlineLink } from '@/components/common'
import { useRoomGraph } from '@/lib/queries'
import { cn, shortId } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws/rooms/$room/graph')({ component: RoomGraphScreen })

/** `ratchet.room.graph.v1` as indented lists (design §4: no free canvas). */
function RoomGraphScreen() {
  const { ws, room: id } = Route.useParams()
  const graph = useRoomGraph(ws, id)
  if (graph.isPending) return <Loading />
  if (graph.isError) return <ErrorBox error={graph.error} />
  const { room, plans, decisions, findings } = graph.data
  return (
    <div className="flex max-w-5xl flex-col gap-8">
      <PageHeader
        crumbs={[
          { label: 'Rooms', to: '/w/$ws/rooms', params: { ws } },
          { label: room.name, to: '/w/$ws/rooms/$room', params: { ws, room: id } },
        ]}
        title="Plans and decisions"
        meta="What this Room has settled: frozen plans, recorded decisions and review findings."
      />
      <Section title="Plans" count={plans.length}>
        {plans.length === 0 ? (
          <Empty>No plan has been frozen in this Room.</Empty>
        ) : (
          <div className="divide-y divide-border border-y border-border">
            {plans.map((chain) => (
              <div key={chain.task_id} className="py-4">
                <Link to="/w/$ws/tasks/$task" params={{ ws, task: chain.task_id }} className={inlineLink}>
                  Task {shortId(chain.task_id)}
                </Link>
                <ol className="mt-3 flex flex-col gap-2.5 border-l border-border-strong pl-4">
                  {chain.nodes.map((node) => (
                    <li key={node.plan.id} className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
                      <StateBadge state={node.edge} tone="neutral" />
                      <span className="text-foreground">Plan</span>
                      <Id id={node.plan.id} />
                      {node.frozen_by && <span className="text-muted">frozen by {node.frozen_by}</span>}
                      {node.supersedes_plan_artifact_id && (
                        <span className="text-muted" title={node.supersedes_plan_artifact_id}>
                          replaces {shortId(node.supersedes_plan_artifact_id)}
                        </span>
                      )}
                    </li>
                  ))}
                </ol>
              </div>
            ))}
          </div>
        )}
      </Section>
      <Section title="Decisions" count={decisions.length}>
        {decisions.length === 0 ? (
          <Empty>No decision has been recorded in this Room.</Empty>
        ) : (
          <List>
            {decisions.map(({ decision, superseded_by }) => (
              <li key={decision.id} className="px-4 py-3.5">
                <div className="flex items-center gap-2.5">
                  <StateBadge state={decision.status} />
                  {superseded_by && (
                    <span className="text-[12px] text-muted" title={superseded_by}>
                      replaced by {shortId(superseded_by)}
                    </span>
                  )}
                  <Link
                    to="/w/$ws/decisions/$id"
                    params={{ ws, id: decision.id }}
                    className={cn(inlineLink, 'ml-auto text-[12px]')}
                  >
                    Why this decision
                  </Link>
                </div>
                <Text className="mt-2 leading-relaxed text-foreground">{decision.statement}</Text>
              </li>
            ))}
          </List>
        )}
      </Section>
      <Section title="Review findings" count={findings.length}>
        {findings.length === 0 ? (
          <Empty>No review has raised a finding.</Empty>
        ) : (
          <List>
            {findings.map(({ finding, review_run }) => (
              <li key={finding.id} className="px-4 py-3.5">
                <div className="flex items-center gap-2.5">
                  <StateBadge state={finding.severity} tone="attention" />
                  <span className="min-w-0 truncate font-medium text-foreground">{finding.title}</span>
                  <Link
                    to="/w/$ws/runs/$run"
                    params={{ ws, run: review_run.id }}
                    className={cn(inlineLink, 'ml-auto shrink-0 text-[12px]')}
                  >
                    Review run {shortId(review_run.id)}
                  </Link>
                </div>
                <Text className="mt-2 leading-relaxed text-muted">{finding.description}</Text>
                {finding.requested_change && (
                  <p className="mt-2 rounded-lg border border-border bg-well px-3 py-2 text-[12.5px]">
                    <span className="font-medium text-muted">Requested change: </span>
                    {finding.requested_change}
                  </p>
                )}
              </li>
            ))}
          </List>
        )}
      </Section>
    </div>
  )
}
