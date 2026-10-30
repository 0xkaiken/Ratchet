import { Link, createFileRoute } from '@tanstack/react-router'

import { Empty, ErrorBox, Id, Loading, PageHeader, Section, StateBadge, Text } from '@/components/common'
import { Button } from '@/components/ui/button'
import { useDiscussion, useOperation } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/discussions/$id')({ component: DiscussionScreen })

/** The `relay.discussion.v1` view: stages, outputs, escalation, resume. */
function DiscussionScreen() {
  const { ws, id } = Route.useParams()
  const discussion = useDiscussion(ws, id)
  const resume = useOperation('startDiscuss')
  if (discussion.isPending) return <Loading />
  if (discussion.isError) return <ErrorBox error={discussion.error} />
  const view = discussion.data
  const status = view.escalation ? 'escalated' : (view.progress?.status ?? 'unknown')
  return (
    <div className="flex max-w-5xl flex-col gap-6">
      <PageHeader
        title={view.topic ?? 'Discussion'}
        meta={
          <>
            <Id id={id} />
            <span className="font-mono">
              {view.protocol?.name} v{view.protocol?.version}
            </span>
            <StateBadge state={status} />
            {view.room_id && (
              <Link to="/w/$ws/rooms/$room" params={{ ws, room: view.room_id }} className="hover:underline">
                its Room
              </Link>
            )}
          </>
        }
        actions={
          status !== 'complete' && (
            <Button disabled={resume.isPending} onClick={() => resume.mutate({ workspace: ws, resume: id })}>
              {resume.isPending ? 'Resuming…' : 'Resume'}
            </Button>
          )
        }
      />
      <ErrorBox error={resume.error ?? (resume.data?.status === 'failed' ? resume.data.error : null)} />
      {view.escalation && (
        <div role="alert" className="rounded-md border border-attention p-3">
          <p className="font-medium text-attention">
            Stopped: <span className="font-mono">{view.escalation.stop_reason}</span>
            {view.escalation.refusal_code && <span className="font-mono"> · {view.escalation.refusal_code}</span>}
          </p>
          <p className="mt-1">{view.escalation.next_action}</p>
        </div>
      )}
      {view.next_action && !view.escalation && <p className="text-muted">{view.next_action}</p>}
      <Section title="Stages">
        {view.progress?.stages.length ? (
          <ol className="flex flex-col gap-2">
            {view.progress.stages.map((stage) => (
              <li key={`${stage.stage}:${stage.occurrence}`} className="rounded-md border border-border bg-surface p-3">
                <div className="flex items-center gap-2">
                  <span className="font-mono font-medium">{stage.stage}</span>
                  <StateBadge state={stage.status} />
                  {stage.reason && <span className="font-mono text-muted">{stage.reason}</span>}
                </div>
                <ul className="mt-1 flex flex-wrap gap-2">
                  {stage.requests.map((request) => (
                    <li key={request.role} className="flex items-center gap-1">
                      <span className="font-mono">@{request.role}</span>
                      <StateBadge state={request.state} />
                    </li>
                  ))}
                </ul>
              </li>
            ))}
          </ol>
        ) : (
          <Empty>No stage has run.</Empty>
        )}
      </Section>
      <Section title="Outputs">
        {view.outputs.length === 0 ? (
          <Empty>No outputs yet.</Empty>
        ) : (
          <ol className="flex flex-col gap-2" data-testid="discussion-outputs">
            {view.outputs.map((output) => (
              <li key={output.message_id} className="rounded-md border border-border bg-surface p-3">
                <div className="flex items-center gap-2 text-[12px] text-muted">
                  <span className="font-mono text-foreground">{output.type}</span>
                  <span>{output.sender}</span>
                  <span className="font-mono">{output.stage}</span>
                </div>
                <Text className="mt-1">{output.content}</Text>
              </li>
            ))}
          </ol>
        )}
      </Section>
    </div>
  )
}
