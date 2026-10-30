// The dialogs that start work (design §4, §6). Long-running ones go
// through `useOperation` and show the settled operation; nothing is
// optimistic, and every human identity is explicit.

import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { type FormEvent, type ReactNode, useState } from 'react'

import { ErrorBox, StateBadge, Text } from '@/components/common'
import { IdentityField, useIdentity, validIdentity } from '@/components/identity'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Field, Input, Select, Textarea } from '@/components/ui/field'
import { useAgents, useOperation } from '@/lib/queries'
import { relay, unwrap } from '@/lib/relay'
import type { AskReport, BuildReport, Operation, Room } from '@/lib/types'

const ROLES = [
  'researcher',
  'planner',
  'architect',
  'implementer',
  'reviewer',
  'adversarial_reviewer',
  'critic',
  'domain_expert',
  'repository_expert',
  'moderator',
  'participant',
]

function Form({
  onSubmit,
  children,
  submit,
  busy,
  disabled,
}: {
  onSubmit: () => void
  children: ReactNode
  submit: string
  busy: boolean
  disabled?: boolean
}) {
  return (
    <form
      className="flex flex-col gap-3"
      onSubmit={(event: FormEvent) => {
        event.preventDefault()
        onSubmit()
      }}
    >
      {children}
      <div className="flex justify-end gap-2">
        <Button type="submit" variant="primary" disabled={busy || disabled}>
          {busy ? 'Running…' : submit}
        </Button>
      </div>
    </form>
  )
}

/** A settled operation's failure, or nothing. */
function OperationError({ op }: { op: Operation | undefined }) {
  if (!op || op.status !== 'failed') return null
  return <ErrorBox error={op.error} />
}

export function AskDialog({ ws, open, onClose }: { ws: string; open: boolean; onClose: () => void }) {
  const agents = useAgents(ws)
  const [agent, setAgent] = useState('')
  const [role, setRole] = useState('researcher')
  const [model, setModel] = useState('')
  const [prompt, setPrompt] = useState('')
  const ask = useOperation('startAsk')
  const report = ask.data?.status === 'succeeded' ? (ask.data.result as AskReport) : null
  const chosen = agent || agents.data?.[0]?.name || ''
  return (
    <Dialog open={open} onClose={onClose} title="Ask an agent" className="w-[min(720px,calc(100vw-32px))]">
      <Form
        submit="Ask"
        busy={ask.isPending}
        disabled={!chosen || !prompt.trim()}
        onSubmit={() =>
          ask.mutate({
            workspace: ws,
            agent: chosen,
            prompt,
            role: role as never,
            ...(model ? { model } : {}),
          })
        }
      >
        <div className="grid grid-cols-3 gap-3">
          <Field label="Agent">
            <Select value={chosen} onChange={(e) => setAgent(e.target.value)} name="agent">
              {agents.data?.map((a) => (
                <option key={a.name} value={a.name}>
                  {a.name}
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Role">
            <Select value={role} onChange={(e) => setRole(e.target.value)}>
              {ROLES.map((r) => (
                <option key={r}>{r}</option>
              ))}
            </Select>
          </Field>
          <Field label="Model override">
            <Input value={model} onChange={(e) => setModel(e.target.value)} placeholder="configured" />
          </Field>
        </div>
        <Field label="Prompt">
          <Textarea value={prompt} onChange={(e) => setPrompt(e.target.value)} name="prompt" />
        </Field>
      </Form>
      <ErrorBox error={ask.error} />
      <OperationError op={ask.data} />
      {report && (
        <section className="flex flex-col gap-2 rounded-md border border-border p-3" data-testid="ask-result">
          <div className="flex items-center gap-2 text-muted">
            {report.provider} · {report.model ?? 'default'} · <StateBadge state={report.run.status} />
          </div>
          {report.error ? <ErrorBox error={{ message: report.error }} /> : <Text>{report.output || '(empty response)'}</Text>}
        </section>
      )}
    </Dialog>
  )
}

export function BuildDialog({ ws, open, onClose }: { ws: string; open: boolean; onClose: () => void }) {
  const agents = useAgents(ws)
  const navigate = useNavigate()
  const [prompt, setPrompt] = useState('')
  const [agent, setAgent] = useState('')
  const [model, setModel] = useState('')
  const build = useOperation('startBuild')
  const harness = agents.data?.filter((a) => a.backend === 'harness') ?? []
  return (
    <Dialog open={open} onClose={onClose} title="Build" className="w-[min(720px,calc(100vw-32px))]">
      <p className="text-muted">
        Builds need a clean working tree: commit or stash first, or the build is refused before it starts.
      </p>
      <Form
        submit="Build"
        busy={build.isPending}
        disabled={!prompt.trim()}
        onSubmit={() =>
          build.mutate(
            { workspace: ws, prompt, ...(agent ? { agent } : {}), ...(model ? { model } : {}) },
            {
              onSuccess: (op) => {
                const report = op.result as BuildReport | null
                if (report) {
                  onClose()
                  void navigate({ to: '/w/$ws/tasks/$task', params: { ws, task: report.view.task.id } })
                }
              },
            },
          )
        }
      >
        <Field label="What to implement">
          <Textarea value={prompt} onChange={(e) => setPrompt(e.target.value)} name="prompt" />
        </Field>
        <div className="grid grid-cols-2 gap-3">
          <Field label="Harness agent">
            <Select value={agent} onChange={(e) => setAgent(e.target.value)} name="agent">
              <option value="">auto-select</option>
              {harness.map((a) => (
                <option key={a.name} value={a.name}>
                  {a.name}
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Model override">
            <Input value={model} onChange={(e) => setModel(e.target.value)} placeholder="configured" />
          </Field>
        </div>
      </Form>
      <ErrorBox error={build.error} />
      <OperationError op={build.data} />
    </Dialog>
  )
}

export function ContinueDialog({
  ws,
  taskId,
  open,
  onClose,
}: {
  ws: string
  taskId: string
  open: boolean
  onClose: () => void
}) {
  const [settle, setSettle] = useState(false)
  const run = useOperation('startContinue')
  return (
    <Dialog open={open} onClose={onClose} title="Continue build">
      <Form
        submit="Continue"
        busy={run.isPending}
        onSubmit={() =>
          run.mutate(
            { workspace: ws, taskId, settleInterrupted: settle },
            { onSuccess: (op) => op.status === 'succeeded' && onClose() },
          )
        }
      >
        <label className="flex items-start gap-2">
          <input type="checkbox" checked={settle} onChange={(e) => setSettle(e.target.checked)} className="mt-1" />
          <span>
            Settle interrupted runs
            <span className="block text-muted">
              Marks build-owned runs left running by a crash as cancelled before resuming
              (`--settle-interrupted`).
            </span>
          </span>
        </label>
      </Form>
      <ErrorBox error={run.error} />
      <OperationError op={run.data} />
    </Dialog>
  )
}

export function NewRoomDialog({ ws, open, onClose }: { ws: string; open: boolean; onClose: () => void }) {
  const navigate = useNavigate()
  const queries = useQueryClient()
  const [name, setName] = useState('')
  const create = useMutation({
    mutationFn: () => unwrap<Room>(relay().createRoom({ workspace: ws, name })),
    onSuccess: (room) => {
      void queries.invalidateQueries({ queryKey: [ws] })
      onClose()
      void navigate({ to: '/w/$ws/rooms/$room', params: { ws, room: room.id } })
    },
  })
  return (
    <Dialog open={open} onClose={onClose} title="New Room">
      <p className="text-muted">Seats come from the configured role bindings, as `relay room create` does.</p>
      <Form submit="Create" busy={create.isPending} disabled={!name.trim()} onSubmit={() => create.mutate()}>
        <Field label="Name">
          <Input value={name} onChange={(e) => setName(e.target.value)} name="name" />
        </Field>
      </Form>
      <ErrorBox error={create.error} />
    </Dialog>
  )
}

export function DiscussDialog({ ws, open, onClose }: { ws: string; open: boolean; onClose: () => void }) {
  const navigate = useNavigate()
  const [topic, setTopic] = useState('')
  const [protocol, setProtocol] = useState('')
  const discuss = useOperation('startDiscuss')
  return (
    <Dialog open={open} onClose={onClose} title="Start a discussion">
      <Form
        submit="Start"
        busy={discuss.isPending}
        disabled={!topic.trim()}
        onSubmit={() =>
          discuss.mutate(
            { workspace: ws, topic, ...(protocol ? { protocol } : {}) },
            {
              onSuccess: (op) => {
                const view = op.result as { execution_id: string | null } | null
                if (view?.execution_id) {
                  onClose()
                  void navigate({ to: '/w/$ws/discussions/$id', params: { ws, id: view.execution_id } })
                }
              },
            },
          )
        }
      >
        <Field label="Topic">
          <Textarea value={topic} onChange={(e) => setTopic(e.target.value)} name="topic" />
        </Field>
        <Field label="Protocol" hint="Empty: the bundled debate. Otherwise a workspace-relative file, e.g. protocols/review.yaml.">
          <Input value={protocol} onChange={(e) => setProtocol(e.target.value)} name="protocol" />
        </Field>
      </Form>
      <ErrorBox error={discuss.error} />
      <OperationError op={discuss.data} />
    </Dialog>
  )
}

export function ApproveDialog({
  ws,
  task,
  open,
  onClose,
}: {
  ws: string
  task: { id: string; title: string }
  open: boolean
  onClose: () => void
}) {
  const queries = useQueryClient()
  const [by, setBy, error] = useIdentity()
  const approve = useMutation({
    mutationFn: () => unwrap(relay().approve({ workspace: ws, taskId: task.id, by })),
    onSuccess: () => {
      void queries.invalidateQueries({ queryKey: [ws] })
      onClose()
    },
  })
  return (
    <Dialog open={open} onClose={onClose} title="Approve task">
      <p>
        Record the human approval that closes <strong>{task.title}</strong>{' '}
        <span className="font-mono text-muted">{task.id}</span>.
      </p>
      <IdentityField value={by} onChange={setBy} error={error} />
      <div className="flex justify-end gap-2">
        <Button onClick={onClose}>Cancel</Button>
        <Button
          variant="primary"
          disabled={!validIdentity(by) || approve.isPending}
          onClick={() => approve.mutate()}
        >
          Approve as human:{by || '…'}
        </Button>
      </div>
      <ErrorBox error={approve.error} />
    </Dialog>
  )
}
