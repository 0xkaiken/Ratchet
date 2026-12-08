// The inspector drawers that start work (design §4, §6). Long-running ones go
// through `useOperation` and show the settled operation; nothing is
// optimistic, and every human identity is explicit.

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { ChevronRight, LoaderCircle } from 'lucide-react'
import { type FormEvent, type ReactNode, useRef, useState } from 'react'

import type { AgentSetup } from '../../../shared/ipc'

import { ErrorBox, RoleOrb, StateBadge, inlineLink } from '@/components/common'
import { IdentityField, useIdentity, validIdentity } from '@/components/identity'
import { Markdown } from '@/components/markdown'
import { ModelSelect } from '@/components/model-select'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Field, Input, Select, Textarea } from '@/components/ui/field'
import { humanize } from '@/lib/labels'
import { useAgents, useOperation } from '@/lib/queries'
import { DEBATE_ROLES } from '@/lib/roles'
import { ratchet, unwrap } from '@/lib/ratchet'
import type { AskReport, BuildReport, Operation, Room } from '@/lib/types'

export const ROLES = [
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
  busyLabel = 'Running…',
  busy,
  disabled,
  onCancel,
}: {
  onSubmit: () => void
  children: ReactNode
  submit: string
  busyLabel?: string
  busy: boolean
  disabled?: boolean
  onCancel?: () => void
}) {
  return (
    <form
      className="flex flex-col gap-5"
      onSubmit={(event: FormEvent) => {
        event.preventDefault()
        onSubmit()
      }}
    >
      {children}
      <div className="flex justify-end gap-2 border-t border-border pt-4">
        {onCancel && (
          <Button variant="ghost" onClick={onCancel}>
            Cancel
          </Button>
        )}
        <Button type="submit" variant="primary" disabled={busy || disabled}>
          {busy && <LoaderCircle size={14} className="animate-spin" aria-hidden />}
          {busy ? busyLabel : submit}
        </Button>
      </div>
    </form>
  )
}

/** Settings most runs leave alone, folded under a crisp hairline rule. */
function Options({ children }: { children: ReactNode }) {
  return (
    <details className="group border-y border-border py-3">
      <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 rounded-sm text-[12px] font-medium text-muted transition-colors duration-140 hover:text-foreground focus-visible:outline-2 focus-visible:outline-accent">
        <ChevronRight size={13} className="transition-transform duration-150 group-open:rotate-90" aria-hidden />
        Options
      </summary>
      <div className="mt-3.5 grid grid-cols-2 gap-3.5">{children}</div>
    </details>
  )
}

/** Shown while agents work: the wait is long, and closing does not stop it. */
const StillRunning = ({ children }: { children: string }) => (
  <p className="border-l-2 border-progress bg-progress/[0.07] px-3.5 py-2.5 text-[12px] text-muted" role="status">
    {children} This can take several minutes. It keeps running if you close this, and shows under Activity.
  </p>
)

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
    <Dialog
      open={open}
      onClose={onClose}
      title="Ask an agent"
      description="One question to one agent. The answer comes back here and is recorded as a run."
      className="w-[min(620px,92vw)]"
    >
      <Form
        submit="Ask"
        busyLabel="Waiting for the answer…"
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
        <Field label="Agent">
          <Select
            value={chosen}
            onChange={(e) => {
              setAgent(e.target.value)
              setModel('')
            }}
            name="agent"
          >
            {agents.data?.map((a) => (
              <option key={a.name} value={a.name}>
                {a.name}
              </option>
            ))}
          </Select>
        </Field>
        <Field label="Question">
          <Textarea value={prompt} onChange={(e) => setPrompt(e.target.value)} name="prompt" />
        </Field>
        <Options>
          <Field label="Role" hint="The role the agent answers in.">
            <Select value={role} onChange={(e) => setRole(e.target.value)}>
              {ROLES.map((r) => (
                <option key={r} value={r}>
                  {humanize(r)}
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Model">
            <ModelSelect
              workspace={ws}
              agent={chosen}
              label="Model"
              value={model}
              onChange={setModel}
              fallback={agents.data?.find((a) => a.name === chosen)?.configured_model}
            />
          </Field>
        </Options>
      </Form>
      <ErrorBox error={ask.error} />
      <OperationError op={ask.data} />
      {report && (
        <section className="flex flex-col gap-3 border-t border-border pt-4" data-testid="ask-result">
          <div className="flex items-center gap-2.5 text-[12px] text-muted">
            <RoleOrb name={report.provider} size="sm" />
            <span className="font-medium text-foreground">{report.provider}</span>
            <span className="font-mono text-faint">{report.model ?? 'default model'}</span>
            <StateBadge state={report.run.status} className="ml-auto" />
          </div>
          {report.error ? (
            <ErrorBox error={{ message: report.error }} />
          ) : (
            <Markdown>{report.output || '(empty response)'}</Markdown>
          )}
        </section>
      )}
    </Dialog>
  )
}

export function BuildDialog({
  ws,
  open,
  onClose,
  initialPrompt = '',
}: {
  ws: string
  open: boolean
  onClose: () => void
  initialPrompt?: string
}) {
  const agents = useAgents(ws)
  const navigate = useNavigate()
  const [prompt, setPrompt] = useState(initialPrompt)
  const stillOpen = useRef(open)
  stillOpen.current = open
  const [agent, setAgent] = useState('')
  const [model, setModel] = useState('')
  const build = useOperation('startBuild')
  const runner = agents.data?.filter((a) => a.backend === 'runner' || a.backend === 'harness') ?? []
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Build"
      description="An agent plans the change, implements it, then it is verified and reviewed. It stops for your approval."
      className="w-[min(600px,92vw)]"
    >
      <Form
        submit="Build"
        busyLabel="Building…"
        busy={build.isPending}
        disabled={!prompt.trim()}
        onSubmit={() =>
          build.mutate(
            { workspace: ws, prompt, ...(agent ? { agent } : {}), ...(model ? { model } : {}) },
            {
              onSuccess: (op) => {
                const report = op.result as BuildReport | null
                if (report && stillOpen.current) {
                  onClose()
                  void navigate({ to: '/w/$ws/tasks/$task', params: { ws, task: report.view.task.id } })
                }
              },
            },
          )
        }
      >
        <Field
          label="What to implement"
          hint="Needs a clean working tree: commit or stash first, or the build is refused before it starts."
        >
          <Textarea value={prompt} onChange={(e) => setPrompt(e.target.value)} name="prompt" rows={5} />
        </Field>
        {agents.isSuccess && runner.length === 0 && (
          <p className="border-l-2 border-attention bg-attention/[0.08] px-3.5 py-2.5 text-pretty">
            No coding agent is set up in this workspace, so a build has nobody to run it.{' '}
            <Link to="/w/$ws/agents" params={{ ws }} className={inlineLink} onClick={onClose}>
              Add one
            </Link>
          </p>
        )}
        <Field label="Coding agent">
          <Select
            value={agent}
            onChange={(e) => {
              setAgent(e.target.value)
              setModel('')
            }}
            name="agent"
          >
            <option value="">Choose for me</option>
            {runner.map((a) => (
              <option key={a.name} value={a.name}>
                {a.name}
              </option>
            ))}
          </Select>
        </Field>
        <Options>
          <Field label="Model" hint={agent ? undefined : 'Pick a coding agent to choose its model.'}>
            <ModelSelect
              workspace={ws}
              agent={agent}
              label="Model"
              value={model}
              onChange={setModel}
              fallback={runner.find((a) => a.name === agent)?.configured_model}
            />
          </Field>
        </Options>
      </Form>
      {build.isPending && <StillRunning>The agent is working.</StillRunning>}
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
    <Dialog
      open={open}
      onClose={onClose}
      title="Continue build"
      description="Picks the build up from its current state and runs it to the next stop."
    >
      <Form
        submit="Continue"
        busyLabel="Building…"
        busy={run.isPending}
        onCancel={onClose}
        onSubmit={() =>
          run.mutate(
            { workspace: ws, taskId, settleInterrupted: settle },
            { onSuccess: (op) => op.status === 'succeeded' && onClose() },
          )
        }
      >
        <label className="flex items-start gap-2.5 border-y border-border bg-well/60 px-3.5 py-3">
          <input
            type="checkbox"
            checked={settle}
            onChange={(e) => setSettle(e.target.checked)}
            className="mt-0.5 accent-(--primary)"
          />
          <span>
            <span className="font-medium">Settle interrupted runs</span>
            <span className="mt-0.5 block text-pretty text-[12px] text-muted">
              Use after a crash: runs this build left running are marked cancelled before it resumes.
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
  // A Room takes its seats from the role bindings: with none, there is no Room to make.
  const setup = useQuery({
    queryKey: ['agent-setup', ws],
    queryFn: () => unwrap<AgentSetup>(ratchet().agentSetup({ workspace: ws })),
    enabled: open,
  })
  const noRoles = setup.isSuccess && Object.keys(setup.data.roles).length === 0
  const create = useMutation({
    mutationFn: () => unwrap<Room>(ratchet().createRoom({ workspace: ws, name })),
    onSuccess: (room) => {
      void queries.invalidateQueries({ queryKey: [ws] })
      onClose()
      void navigate({ to: '/w/$ws/rooms/$room', params: { ws, room: room.id } })
    },
  })
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="New Room"
      description="A lasting space with one seat per role. Its seats start from the roles on the Agents screen."
    >
      {noRoles && (
        <p className="border-l-2 border-attention bg-attention/[0.08] px-3.5 py-2.5 text-pretty">
          No role has an agent yet, so a Room would have no seats.{' '}
          <Link to="/w/$ws/agents" params={{ ws }} className={inlineLink} onClick={onClose}>
            Give a role to an agent
          </Link>
        </p>
      )}
      <Form
        submit="Create"
        busyLabel="Creating…"
        busy={create.isPending}
        disabled={!name.trim() || noRoles}
        onCancel={onClose}
        onSubmit={() => create.mutate()}
      >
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
  const stillOpen = useRef(open)
  stillOpen.current = open
  const setup = useQuery({
    queryKey: ['agent-setup', ws],
    queryFn: () => unwrap<AgentSetup>(ratchet().agentSetup({ workspace: ws })),
    enabled: open,
  })
  // The built-in debate calls four roles; a protocol file names its own.
  const missing = protocol.trim() || !setup.isSuccess ? [] : DEBATE_ROLES.filter((role) => !setup.data.roles[role])
  // A discussion that could not run settles as a view that carries the reason.
  const refusal =
    discuss.data?.status === 'succeeded'
      ? (discuss.data.result as { error: { code: string; message: string } | null } | null)?.error
      : null
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Start a discussion"
      description="Agents debate one topic in rounds, within a fixed budget. It stops and tells you if the budget runs out."
    >
      {missing.length > 0 && (
        <p className="border-l-2 border-attention bg-attention/[0.08] px-3.5 py-2.5 text-pretty">
          The built-in debate needs an agent in each of its roles. Still empty: {missing.map(humanize).join(', ')}.{' '}
          <Link to="/w/$ws/agents" params={{ ws }} className={inlineLink} onClick={onClose}>
            Give these roles to agents
          </Link>
        </p>
      )}
      <Form
        submit="Start"
        busyLabel="Discussing…"
        busy={discuss.isPending}
        disabled={!topic.trim() || missing.length > 0}
        onCancel={onClose}
        onSubmit={() =>
          discuss.mutate(
            { workspace: ws, topic, ...(protocol ? { protocol } : {}) },
            {
              onSuccess: (op) => {
                const view = op.result as { execution_id: string | null } | null
                if (view?.execution_id && stillOpen.current) {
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
        <Options>
          <div className="col-span-2">
            <Field
              label="Protocol file"
              hint="Empty: the built-in three-round debate. Otherwise a file in this workspace, such as protocols/review.yaml."
            >
              <Input value={protocol} onChange={(e) => setProtocol(e.target.value)} name="protocol" />
            </Field>
          </div>
        </Options>
      </Form>
      {discuss.isPending && <StillRunning>The agents are taking turns.</StillRunning>}
      <ErrorBox error={discuss.error ?? refusal} />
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
  const [by, setBy, error, remember] = useIdentity()
  const approve = useMutation({
    mutationFn: () => unwrap(ratchet().approve({ workspace: ws, taskId: task.id, by })),
    onSuccess: () => {
      remember()
      void queries.invalidateQueries({ queryKey: [ws] })
      onClose()
    },
  })
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Approve task"
      description="Your approval is the last step. It is recorded under your name and marks the task done."
    >
      <div className="border-y border-border bg-well/70 px-3.5 py-3">
        <p className="font-medium text-foreground">{task.title}</p>
        <p className="mt-0.5 font-mono text-[12px] break-all text-muted">{task.id}</p>
      </div>
      <IdentityField value={by} onChange={setBy} error={error} />
      <ErrorBox error={approve.error} />
      <div className="flex justify-end gap-2 border-t border-border pt-4">
        <Button variant="ghost" onClick={onClose}>
          Cancel
        </Button>
        <Button
          variant="primary"
          disabled={!validIdentity(by) || approve.isPending}
          onClick={() => approve.mutate()}
        >
          Approve as human:{by || '…'}
        </Button>
      </div>
    </Dialog>
  )
}
