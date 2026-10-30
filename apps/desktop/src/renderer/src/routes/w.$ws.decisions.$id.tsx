import { Link, createFileRoute } from '@tanstack/react-router'

import { ErrorBox, Id, Loading, PageHeader, Section, StateBadge, Text } from '@/components/common'
import { useWhy } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/decisions/$id')({ component: WhyScreen })

/**
 * `relay why`: the decision, the exchange that produced it, the provenance
 * graph, and every link the ledger did not record, named as such.
 */
function WhyScreen() {
  const { ws, id } = Route.useParams()
  const why = useWhy(ws, id)
  if (why.isPending) return <Loading />
  if (why.isError) return <ErrorBox error={why.error} />
  const { decision, exchange, graph, supersession, gaps } = why.data
  const allGaps = [...new Set([...gaps, ...graph.gaps])]
  return (
    <div className="flex max-w-4xl flex-col gap-6">
      <PageHeader
        title="Why"
        meta={
          <>
            decision <Id id={decision.id} /> <StateBadge state={decision.status} />
            {decision.room_id && (
              <Link to="/w/$ws/rooms/$room" params={{ ws, room: decision.room_id }} className="hover:underline">
                its Room
              </Link>
            )}
          </>
        }
      />
      <ol className="flex flex-col gap-3 border-l-2 border-border pl-4" data-testid="provenance">
        <li>
          <p className="text-muted">Decision</p>
          <Text className="font-medium">{decision.statement}</Text>
          {decision.rationale && <Text className="text-muted">{decision.rationale}</Text>}
          <p className="text-[12px] text-muted">
            proposed by {decision.proposed_by ?? '—'} · accepted by {decision.accepted_by ?? '—'}
          </p>
        </li>
        <li>
          <p className="text-muted">Reply {exchange?.reply_message_id && <Id id={exchange.reply_message_id} />}</p>
          {exchange?.reply_text ? (
            <Text className="font-mono text-[12px]">{exchange.reply_text}</Text>
          ) : (
            <Gap name="reply not recorded in this ledger" />
          )}
        </li>
        <li>
          <p className="text-muted">Request {exchange?.proposal_message_id && <Id id={exchange.proposal_message_id} />}</p>
          {exchange?.proposal_text ? <Text>{exchange.proposal_text}</Text> : <Gap name="request not recorded in this ledger" />}
        </li>
        {(supersession.predecessor_id || supersession.successor_id) && (
          <li>
            <p className="text-muted">Supersession</p>
            {supersession.predecessor_id && (
              <Link to="/w/$ws/decisions/$id" params={{ ws, id: supersession.predecessor_id }} className="text-accent hover:underline">
                supersedes {supersession.predecessor_id.slice(0, 8)}
              </Link>
            )}{' '}
            {supersession.successor_id && (
              <Link to="/w/$ws/decisions/$id" params={{ ws, id: supersession.successor_id }} className="text-accent hover:underline">
                superseded by {supersession.successor_id.slice(0, 8)}
              </Link>
            )}
          </li>
        )}
      </ol>
      <Section title="Provenance graph">
        <ul className="flex flex-col gap-1">
          {Object.entries(graph.nodes).map(([kind, nodes]) =>
            nodes.length === 0 ? (
              <li key={kind} className="flex items-center gap-2">
                <span className="w-24 font-mono text-muted">{kind}</span>
                <Gap name="none recorded" />
              </li>
            ) : (
              nodes.map((node) => (
                <li key={node.provenance_ref} className="flex items-center gap-2">
                  <span className="w-24 font-mono text-muted">{kind}</span>
                  <span className="font-mono text-[12px]">{node.provenance_ref}</span>
                  <span className="truncate">{node.summary}</span>
                </li>
              ))
            ),
          )}
        </ul>
      </Section>
      {allGaps.length > 0 && (
        <Section title="Not recorded in this ledger">
          <ul className="flex flex-wrap gap-1">
            {allGaps.map((gap) => (
              <li key={gap}>
                <Gap name={gap} />
              </li>
            ))}
          </ul>
        </Section>
      )}
    </div>
  )
}

const Gap = ({ name }: { name: string }) => (
  <span className="rounded border border-dashed border-attention px-1.5 font-mono text-[12px] text-attention">{name}</span>
)
