import { Link, createFileRoute } from '@tanstack/react-router'
import type { ReactNode } from 'react'

import { type Crumb, ErrorBox, Id, Loading, PageHeader, Section, StateBadge, Text, inlineLink } from '@/components/common'
import { humanize } from '@/lib/labels'
import { useWhy } from '@/lib/queries'
import { shortId } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws/decisions/$id')({ component: WhyScreen })

/**
 * `ratchet why`: the decision, the exchange that produced it, the provenance
 * graph, and every link the ledger did not record, named as such.
 */
function WhyScreen() {
  const { ws, id } = Route.useParams()
  const why = useWhy(ws, id)
  if (why.isPending) return <Loading />
  if (why.isError) return <ErrorBox error={why.error} />
  const { decision, exchange, graph, supersession, gaps } = why.data
  const allGaps = [...new Set([...gaps, ...graph.gaps])]
  const crumbs: Crumb[] = decision.room_id
    ? [
        { label: 'Rooms', to: '/w/$ws/rooms', params: { ws } },
        { label: 'Room', to: '/w/$ws/rooms/$room', params: { ws, room: decision.room_id } },
      ]
    : [{ label: 'Decision' }]
  return (
    <div className="flex max-w-4xl flex-col gap-8">
      <PageHeader
        crumbs={crumbs}
        title="Why this decision"
        meta={
          <>
            <StateBadge state={decision.status} />
            <Id id={decision.id} />
            <span className="text-[12px]">Traced from the ledger alone.</span>
          </>
        }
      />
      <ol className="flex flex-col" data-testid="provenance">
        <Step label="The decision">
          <div className="border-l-2 border-accent bg-well/55 px-4 py-3">
            <Text className="text-[15px] leading-relaxed font-medium text-foreground">{decision.statement}</Text>
            {decision.rationale && <Text className="mt-1.5 leading-relaxed text-muted">{decision.rationale}</Text>}
            <p className="mt-2 text-[12px] text-faint">
              Proposed by {decision.proposed_by ?? 'not recorded'}, accepted by {decision.accepted_by ?? 'not recorded'}
            </p>
          </div>
        </Step>
        <Step label="came from this reply" id={exchange?.reply_message_id}>
          {exchange?.reply_text ? (
            <Text className="border-y border-border bg-well px-4 py-3 font-mono text-[12px] leading-relaxed text-foreground/92">
              {exchange.reply_text}
            </Text>
          ) : (
            <Gap name="The reply is not recorded in this ledger" />
          )}
        </Step>
        <Step
          label="to this request"
          id={exchange?.proposal_message_id}
          last={!supersession.predecessor_id && !supersession.successor_id}
        >
          {exchange?.proposal_text ? (
            <Text className="border-l-2 border-border-strong bg-elevated/45 px-4 py-3 leading-relaxed text-foreground">
              {exchange.proposal_text}
            </Text>
          ) : (
            <Gap name="The request is not recorded in this ledger" />
          )}
        </Step>
        {(supersession.predecessor_id || supersession.successor_id) && (
          <Step label="Related decisions" last>
            <div className="flex flex-wrap gap-x-4 gap-y-1">
              {supersession.predecessor_id && (
                <Link to="/w/$ws/decisions/$id" params={{ ws, id: supersession.predecessor_id }} className={inlineLink}>
                  Replaces {shortId(supersession.predecessor_id)}
                </Link>
              )}
              {supersession.successor_id && (
                <Link to="/w/$ws/decisions/$id" params={{ ws, id: supersession.successor_id }} className={inlineLink}>
                  Replaced by {shortId(supersession.successor_id)}
                </Link>
              )}
            </div>
          </Step>
        )}
      </ol>
      <Section title="What it rests on">
        <dl className="flex flex-col divide-y divide-border border-y border-border">
          {Object.entries(graph.nodes).map(([kind, nodes]) => (
            <div key={kind} className="grid grid-cols-[136px_minmax(0,1fr)] gap-x-4 py-3">
              <dt className="text-[12.5px] font-medium text-muted" title={kind}>
                {humanize(kind)}
              </dt>
              <dd className="flex min-w-0 flex-col gap-1">
                {nodes.length === 0 ? (
                  <span className="text-faint">None recorded</span>
                ) : (
                  nodes.map((node) => (
                    <span key={node.provenance_ref} className="flex min-w-0 items-baseline gap-2.5">
                      <span className="min-w-0 truncate text-foreground">{node.summary}</span>
                      <span className="shrink-0 font-mono text-[11px] text-faint tabular-nums" title={node.provenance_ref}>
                        {node.provenance_ref.length > 28 ? `${node.provenance_ref.slice(0, 28)}…` : node.provenance_ref}
                      </span>
                    </span>
                  ))
                )}
              </dd>
            </div>
          ))}
        </dl>
      </Section>
      {allGaps.length > 0 && (
        <Section title="Not recorded in this ledger" count={allGaps.length}>
          <p className="text-pretty text-muted">
            Older ledgers did not store every link. These are missing here, so they are named instead of guessed.
          </p>
          <ul className="flex flex-wrap gap-1.5">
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

/** One link in the chain from a decision back to what caused it. */
function Step({
  label,
  id,
  last = false,
  children,
}: {
  label: string
  id?: string | null
  last?: boolean
  children: ReactNode
}) {
  return (
    <li className="relative flex gap-4 pb-6 last:pb-0">
      {!last && <span className="absolute top-5 bottom-0 left-[5px] w-px bg-border-strong" aria-hidden />}
      <span className="mt-1.5 size-[11px] shrink-0 rounded-full border-2 border-accent bg-surface" aria-hidden />
      <div className="min-w-0 flex-1">
        <p className="mb-1.5 flex items-center gap-2 text-[12px] text-muted">
          {label}
          {id && <Id id={id} />}
        </p>
        {children}
      </div>
    </li>
  )
}

const Gap = ({ name }: { name: string }) => (
  <span className="inline-flex rounded-full border border-dashed border-attention/55 bg-attention/[0.06] px-2.5 py-0.5 text-[12px] text-attention">
    {name}
  </span>
)
