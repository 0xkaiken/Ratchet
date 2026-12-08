import { Link, createFileRoute } from '@tanstack/react-router'
import { LoaderCircle, TriangleAlert } from 'lucide-react'

import { Empty, ErrorBox, Id, Loading, PageHeader, RoleOrb, Section, StateBadge, inlineLink } from '@/components/common'
import { Markdown } from '@/components/markdown'
import { Button } from '@/components/ui/button'
import { humanize } from '@/lib/labels'
import { useDiscussion, useOperation } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/discussions/$id')({ component: DiscussionScreen })

/** The `ratchet.discussion.v1` view: stages, outputs, escalation, resume. */
function DiscussionScreen() {
  const { ws, id } = Route.useParams()
  const discussion = useDiscussion(ws, id)
  const resume = useOperation('startDiscuss')
  if (discussion.isPending) return <Loading />
  if (discussion.isError) return <ErrorBox error={discussion.error} />
  const view = discussion.data
  const status = view.escalation ? 'escalated' : (view.progress?.status ?? 'unknown')
  const stages = view.progress?.stages ?? []
  return (
    <div className="flex max-w-5xl flex-col gap-8">
      <PageHeader
        crumbs={[{ label: 'Discussions', to: '/w/$ws/discussions', params: { ws } }]}
        title={view.topic ?? 'Discussion'}
        meta={
          <>
            <StateBadge state={status} />
            <Id id={id} />
            {view.protocol && (
              <span className="rounded-md border border-border bg-well px-2 py-0.5 font-mono text-[11.5px] text-muted">
                {view.protocol.name} v{view.protocol.version}
              </span>
            )}
            {view.progress && (
              <span className="text-[12px] tabular-nums">
                {view.progress.completed_stages} of {view.progress.total_stages} stages
              </span>
            )}
            {view.room_id && (
              <Link to="/w/$ws/rooms/$room" params={{ ws, room: view.room_id }} className={inlineLink}>
                Open its Room
              </Link>
            )}
          </>
        }
        actions={
          status !== 'complete' && (
            <Button
              variant="primary"
              disabled={resume.isPending}
              onClick={() => resume.mutate({ workspace: ws, resume: id })}
            >
              {resume.isPending && <LoaderCircle size={14} className="animate-spin" aria-hidden />}
              {resume.isPending ? 'Resuming…' : 'Resume'}
            </Button>
          )
        }
      />
      <ErrorBox
        error={
          resume.error ??
          (resume.data?.status === 'failed'
            ? resume.data.error
            : (resume.data?.result as { error: { code: string; message: string } | null } | null | undefined)?.error)
        }
      />
      {view.escalation && (
        <div
          role="alert"
          className="flex items-start gap-3 border-l-2 border-attention bg-attention/[0.08] px-4 py-3.5"
        >
          <TriangleAlert size={17} className="mt-0.5 shrink-0 text-attention" aria-hidden />
          <div className="min-w-0">
            <p className="font-medium text-foreground">
              Stopped: {humanize(view.escalation.stop_reason).toLowerCase()}
              {view.escalation.refusal_code && (
                <span className="ml-2 font-mono text-[12px] text-muted">{view.escalation.refusal_code}</span>
              )}
            </p>
            <p className="mt-0.5 text-pretty text-muted">{view.escalation.next_action}</p>
          </div>
        </div>
      )}
      {view.next_action && !view.escalation && <p className="text-pretty text-muted">{view.next_action}</p>}
      <Section title="Stages" count={stages.length}>
        {stages.length === 0 ? (
          <Empty>No stage has run yet.</Empty>
        ) : (
          <ol className="divide-y divide-border border-y border-border">
            {stages.map((stage) => (
              <li
                key={`${stage.stage}:${stage.occurrence}`}
                className="flex flex-wrap items-center gap-x-4 gap-y-2 py-3"
              >
                <span className="font-medium text-foreground" title={stage.stage}>
                  {humanize(stage.stage)}
                </span>
                <StateBadge state={stage.status} />
                {stage.reason && <span className="text-[12px] text-muted">{humanize(stage.reason)}</span>}
                <ul className="ml-auto flex flex-wrap gap-x-4 gap-y-1.5">
                  {stage.requests.map((request) => (
                    <li key={request.role} className="flex items-center gap-1.5 text-[12px]">
                      <RoleOrb name={request.role} size="sm" />
                      <span className="text-muted" title={request.role}>
                        {humanize(request.role)}
                      </span>
                      <StateBadge state={request.state} />
                    </li>
                  ))}
                </ul>
              </li>
            ))}
          </ol>
        )}
      </Section>
      <Section title="What was said" count={view.outputs.length}>
        {view.outputs.length === 0 ? (
          <Empty>No one has spoken yet.</Empty>
        ) : (
          <ol className="flex flex-col divide-y divide-border border-y border-border" data-testid="discussion-outputs">
            {view.outputs.map((output) => (
              <li key={output.message_id} className="flex gap-3 py-4">
                <RoleOrb name={output.sender} />
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-x-2.5">
                    <span className="font-semibold text-foreground">{output.sender}</span>
                    <span className="rounded-full border border-border bg-elevated px-2 py-px text-[11px] text-muted" title={output.type}>
                      {humanize(output.type)}
                    </span>
                    <span className="ml-auto text-[12px] text-faint" title={output.stage}>
                      {humanize(output.stage)}
                    </span>
                  </div>
                  <Markdown className="mt-1.5 max-w-[78ch]">{output.content}</Markdown>
                </div>
              </li>
            ))}
          </ol>
        )}
      </Section>
    </div>
  )
}
