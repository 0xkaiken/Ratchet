import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Link, createFileRoute } from '@tanstack/react-router'
import { Check, Copy, GitFork, Hammer, LoaderCircle, MessagesSquare } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { ROLES } from '@/components/actions'
import { Empty, ErrorBox, Id, Loading, PageHeader, Section, StateBadge, Text, When, inlineLink } from '@/components/common'
import { IdentityField, useIdentity, validIdentity } from '@/components/identity'
import { Markdown } from '@/components/markdown'
import { useStart } from '@/components/start'
import { ModelSelect } from '@/components/model-select'
import { Button, buttonVariants } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Field, Input, Select } from '@/components/ui/field'
import { Segmented } from '@/components/ui/segmented'
import { feedKindLabel, humanize } from '@/lib/labels'
import { useAgents, useOperation, useRoom, useSettings } from '@/lib/queries'
import { relay, unwrap } from '@/lib/relay'
import type { FeedEntry, Room } from '@/lib/types'
import { cn, shortId } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws/rooms/$room/')({ component: RoomScreen })

function RoomScreen() {
  const { ws, room: id } = Route.useParams()
  const room = useRoom(ws, id)
  const [freezeFrom, setFreezeFrom] = useState<string | null>(null)
  const [closing, setClosing] = useState(false)
  if (room.isPending) return <Loading />
  if (room.isError) return <ErrorBox error={room.error} />
  const { room: data, feed } = room.data
  const open = data.status === 'open'
  return (
    <div className="flex h-full min-h-[520px] flex-col gap-5">
      <PageHeader
        crumbs={[{ label: 'Rooms', to: '/w/$ws/rooms', params: { ws } }]}
        title={data.name}
        meta={
          <>
            <StateBadge state={data.status} />
            <Id id={data.id} />
            <span className="text-[12px]">
              Created <When at={data.created_at} />
            </span>
          </>
        }
        actions={
          <>
            <Link to="/w/$ws/rooms/$room/graph" params={{ ws, room: id }} className={buttonVariants()}>
              <GitFork size={14} aria-hidden /> Plans and decisions
            </Link>
            {open && (
              <Button variant="danger" onClick={() => setClosing(true)}>
                Close Room…
              </Button>
            )}
          </>
        }
      />
      <div className="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)_264px] gap-8">
        <div className="flex min-h-0 flex-col gap-3">
          <Feed entries={feed} onFreeze={open ? setFreezeFrom : undefined} />
          {open ? (
            <Composer key={data.id} ws={ws} room={data} />
          ) : (
            <p className="rounded-md bg-subtle px-3.5 py-2.5 text-muted">
              This Room is closed. Its feed stays readable, and nothing new can be asked.
            </p>
          )}
        </div>
        <aside className="flex min-h-0 flex-col gap-6 overflow-y-auto">
          <Seats key={data.id} ws={ws} room={data} />
        </aside>
      </div>
      {freezeFrom && (
        <FreezeDialog ws={ws} room={data} fromMessage={freezeFrom} onClose={() => setFreezeFrom(null)} />
      )}
      <CloseDialog ws={ws} room={data} open={closing} onClose={() => setClosing(false)} />
    </div>
  )
}

/** A sender's initial; people are set apart from agents and the system. */
function Monogram({ name }: { name: string }) {
  const human = name.startsWith('human:')
  const bare = name.includes(':') ? name.slice(name.indexOf(':') + 1) : name
  return (
    <span
      aria-hidden
      className={cn(
        'flex size-7 shrink-0 items-center justify-center rounded-md text-[12px] font-semibold uppercase',
        human ? 'bg-primary text-primary-foreground' : 'bg-subtle text-muted',
      )}
    >
      {bare.charAt(0) || '?'}
    </span>
  )
}

/** Copies a message exactly as the ledger holds it, Markdown marks included. */
function CopyText({ text }: { text: string }) {
  const [copied, setCopied] = useState(false)
  return (
    <button
      type="button"
      aria-label="Copy message"
      title="Copy the original text"
      className="rounded-sm p-0.5 text-faint opacity-0 transition-opacity group-hover/message:opacity-100 hover:text-foreground focus-visible:opacity-100"
      onClick={() => {
        void navigator.clipboard.writeText(text).then(() => {
          setCopied(true)
          setTimeout(() => setCopied(false), 1200)
        })
      }}
    >
      {copied ? <Check size={13} aria-hidden /> : <Copy size={13} aria-hidden />}
    </button>
  )
}

/** `message:37e6b531…` → `message 37e6b531`, the full reference on hover. */
function Reference({ value }: { value: string }) {
  const cut = value.indexOf(':')
  const label = cut > 0 ? `${humanize(value.slice(0, cut))} ${shortId(value.slice(cut + 1))}` : value
  return (
    <span title={value} className="rounded-sm bg-subtle px-1.5 py-0.5 font-mono text-[11px] text-muted">
      {label}
    </span>
  )
}

function Feed({ entries, onFreeze }: { entries: FeedEntry[]; onFreeze?: (messageId: string) => void }) {
  const scroller = useRef<HTMLDivElement>(null)
  // A new entry is the reply being waited for: keep the newest in view.
  useEffect(() => {
    const node = scroller.current
    if (node) node.scrollTop = node.scrollHeight
  }, [entries.length])
  if (entries.length === 0) {
    return (
      <div className="flex-1">
        <Empty icon={MessagesSquare} title="Nothing here yet">
          Ask a seat below. Questions, answers and decisions all land in this feed, in order.
        </Empty>
      </div>
    )
  }
  return (
    <div ref={scroller} className="min-h-0 flex-1 overflow-y-auto rounded-lg border border-border">
      <ol className="flex flex-col px-3.5 py-2" data-testid="room-feed">
        {entries.map((entry) => {
          const messageId = entry.entry_id.startsWith('message:') ? entry.entry_id.slice('message:'.length) : null
          if (entry.origin === 'event') {
            return (
              <li
                key={entry.entry_id}
                className="flex items-center gap-3 py-1 text-[12px] text-muted"
                title={`#${entry.sequence} ${entry.kind}${entry.references.length ? `\n${entry.references.join('\n')}` : ''}`}
              >
                <span className="flex w-7 shrink-0 justify-center" aria-hidden>
                  <span className="h-px w-3 bg-border-strong" />
                </span>
                <span className="shrink-0 font-medium">{feedKindLabel(entry.kind)}</span>
                <span className="min-w-0 flex-1 truncate">
                  {entry.text.toLowerCase() === feedKindLabel(entry.kind).toLowerCase() ? '' : entry.text}
                </span>
                <When at={entry.at} />
              </li>
            )
          }
          return (
            <li key={entry.entry_id} className="group/message flex gap-3 py-2.5">
              <Monogram name={entry.sender ?? 'system'} />
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-baseline gap-x-2">
                  <span className="font-semibold">{entry.sender ?? 'system'}</span>
                  {entry.recipient && <span className="text-muted">to {entry.recipient}</span>}
                  <span className="text-[12px] text-muted" title={`#${entry.sequence} ${entry.kind}`}>
                    {feedKindLabel(entry.kind)}
                  </span>
                  <span className="ml-auto flex items-center gap-1.5">
                    <CopyText text={entry.text} />
                    <When at={entry.at} />
                  </span>
                </div>
                {entry.sender?.startsWith('human:') ? (
                  <Text className="mt-0.5 leading-relaxed">{entry.text}</Text>
                ) : (
                  <Markdown className="mt-0.5">{entry.text}</Markdown>
                )}
                {(entry.references.length > 0 || (messageId && onFreeze && entry.kind === 'clarification_response')) && (
                  <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                    {entry.references.map((ref) => (
                      <Reference key={ref} value={ref} />
                    ))}
                    {messageId && onFreeze && entry.kind === 'clarification_response' && (
                      <button
                        type="button"
                        className={cn(inlineLink, 'text-[12px]')}
                        title="Adopt this reply as the plan of a new task"
                        onClick={() => onFreeze(messageId)}
                      >
                        Freeze as plan…
                      </button>
                    )}
                  </div>
                )}
              </div>
            </li>
          )
        })}
      </ol>
    </div>
  )
}

function useRoomModel(ws: string, agent: string | undefined) {
  const agents = useAgents(ws)
  const settings = useSettings()
  const models = settings.data?.roomModelDefaults[ws]
  return {
    saved: agent && models && Object.hasOwn(models, agent) ? models[agent] : undefined,
    configured: agents.data?.find((item) => item.name === agent)?.configured_model,
  }
}

function Seats({ ws, room }: { ws: string; room: Room }) {
  const agents = useAgents(ws)
  const queries = useQueryClient()
  const [role, setRole] = useState('')
  const [agent, setAgent] = useState('')
  const [model, setModel] = useState('')
  const defaults = useRoomModel(ws, agent)
  const changeRole = (value: string) => {
    const seat = room.members.find((member) => member.role === value)
    setRole(value)
    setAgent(seat?.agent ?? '')
    setModel(seat?.model ?? '')
  }
  const changeAgent = (value: string) => {
    const seat = room.members.find((member) => member.role === role && member.agent === value)
    setAgent(value)
    setModel(seat?.model ?? '')
  }
  const bind = useMutation({
    mutationFn: () => unwrap(relay().bindSeat({ workspace: ws, id: room.id, role: role as never, agent, model: model.trim() })),
    onSuccess: async () => {
      await queries.invalidateQueries({ queryKey: [ws] })
    },
  })
  return (
    <Section title="Seats" count={room.members.length}>
      {room.members.length === 0 ? (
        <Empty>No seats. Bind a role to an agent below.</Empty>
      ) : (
        <ul className="flex flex-col gap-1.5">
          {room.members.map((seat) => (
            <li key={seat.role} className="flex items-center gap-2.5">
              <Monogram name={seat.role} />
              <span className="min-w-0">
                <span className="block truncate font-medium" title={seat.role}>
                  {humanize(seat.role)}
                </span>
                <span className="block truncate text-[12px] text-muted" title={seat.model}>
                  {seat.model ? `${seat.agent} · ${seat.model}` : seat.agent}
                </span>
              </span>
            </li>
          ))}
        </ul>
      )}
      {room.status === 'open' && (
        <details className="group mt-1">
          <summary className="w-fit cursor-pointer list-none rounded-sm text-[12px] font-medium text-muted hover:text-foreground focus-visible:outline-2 focus-visible:outline-accent">
            Change who sits where
          </summary>
          <form
            className="mt-2.5 flex flex-col gap-2"
            onSubmit={(event) => {
              event.preventDefault()
              bind.mutate()
            }}
          >
            <Select value={role} onChange={(e) => changeRole(e.target.value)} aria-label="Seat role" disabled={bind.isPending}>
              <option value="">Role</option>
              {ROLES.map((r) => (
                <option key={r} value={r}>
                  {humanize(r)}
                </option>
              ))}
            </Select>
            <Select value={agent} onChange={(e) => changeAgent(e.target.value)} aria-label="Seat agent" disabled={bind.isPending}>
              <option value="">Agent</option>
              {agents.data?.map((a) => (
                <option key={a.name}>{a.name}</option>
              ))}
            </Select>
            <Field label="Seat model">
              <ModelSelect
                workspace={ws}
                agent={agent}
                label="Seat model"
                value={model}
                onChange={setModel}
                fallback={defaults.saved ?? defaults.configured}
                configured={defaults.configured}
                disabled={!agent || bind.isPending}
              />
            </Field>
            <Button type="submit" size="sm" disabled={!role || !agent || bind.isPending}>
              Bind seat
            </Button>
          </form>
        </details>
      )}
      <ErrorBox error={bind.error} />
    </Section>
  )
}

const MODES = [
  { value: 'ask', label: 'Question' },
  { value: 'decide', label: 'Decision' },
] as const

/** Ask a seat, or ask the planner for a canonical decision. */
function Composer({ ws, room }: { ws: string; room: Room }) {
  const [mode, setMode] = useState<'ask' | 'decide'>('ask')
  const [target, setTarget] = useState('')
  const [messageModel, setMessageModel] = useState('')
  const [text, setText] = useState('')
  const [by, setBy, identityError, remember] = useIdentity()
  const { start, ready } = useStart()
  const planner = room.members.find((seat) => seat.role === 'planner')
  const seat = mode === 'decide' ? planner : room.members.find((seat) => seat.role === target) ?? planner ?? room.members[0]
  const defaults = useRoomModel(ws, seat?.agent)
  const planning = mode === 'ask' && seat?.role === 'planner'
  const ask = useOperation('startRoomAsk')
  const decide = useOperation('startRoomDecide')
  const running = ask.isPending || decide.isPending
  const last = mode === 'ask' ? ask : decide
  const decision =
    mode === 'decide' && decide.data?.status === 'succeeded'
      ? (decide.data.result as { decision: { id: string; statement: string } | null }).decision
      : undefined
  return (
    <div className="flex flex-col gap-2">
      <ErrorBox error={last.error} />
      {last.data?.status === 'failed' && <ErrorBox error={last.data.error} />}
      {decision === null && (
        <ErrorBox
          error={{
            code: 'no_decision',
            message: 'The reply did not carry a valid decision, so nothing was recorded.',
          }}
        />
      )}
      {decision && (
        <Link
          to="/w/$ws/decisions/$id"
          params={{ ws, id: decision.id }}
          className="rounded-md bg-done/12 px-3.5 py-2 text-done hover:underline"
        >
          Decision recorded: {decision.statement}
        </Link>
      )}
      <form
        className="rounded-lg border border-border-strong transition-colors focus-within:border-accent"
        onSubmit={(event) => {
          event.preventDefault()
          if (!seat || running || !text.trim() || !validIdentity(by)) return
          const model = messageModel.trim() || (seat.model ? undefined : defaults.saved)
          const base = { workspace: ws, by, room: room.id, target: `@${seat.role}`, model }
          const clear = (operation: { status: string }) => {
            if (operation.status === 'succeeded') {
              remember()
              setText('')
              setMessageModel('')
            }
          }
          if (mode === 'ask') ask.mutate({ ...base, prompt: text }, { onSuccess: clear })
          else decide.mutate({ ...base, question: text }, { onSuccess: clear })
        }}
      >
        <div className="flex flex-wrap items-center gap-2.5 border-b border-border px-2.5 py-1.5">
          <Segmented label="Kind of request" value={mode} onChange={(value) => {
            setMode(value)
            setMessageModel('')
          }} options={MODES} />
          {mode === 'ask' ? (
            <>
              <span className="text-[12px] text-muted">to</span>
              <Select
                value={seat?.role ?? ''}
                onChange={(e) => {
                  setTarget(e.target.value)
                  setMessageModel('')
                }}
                name="seat"
                aria-label="Seat"
                className="h-7 w-48"
                disabled={running || !seat}
              >
                {!seat && <option value="">No seats</option>}
                {room.members.map((seat) => (
                  <option key={seat.role} value={seat.role}>
                    {humanize(seat.role)} ({seat.agent})
                  </option>
                ))}
              </Select>
            </>
          ) : (
            <span className="truncate text-[12px] text-muted">
              The planner seat answers, and its answer is recorded as a decision.
            </span>
          )}
          <label className="ml-auto flex w-60 max-w-full items-baseline gap-2 text-[12px] text-muted [&>div]:flex-1">
            Model
            <ModelSelect
              workspace={ws}
              agent={seat?.agent ?? ''}
              label="Message model"
              value={messageModel}
              onChange={setMessageModel}
              fallback={seat?.model ?? defaults.saved ?? defaults.configured}
              configured={defaults.configured}
              disabled={running || !seat}
            />
          </label>
        </div>
        {planning && <p className="px-3.5 pt-2.5 text-[12px] font-medium text-muted">Plan with the Planner</p>}
        <textarea
          value={text}
          onChange={(e) => setText(e.target.value)}
          name="question"
          aria-label={mode === 'ask' ? 'Question' : 'Question to decide'}
          placeholder={planning ? 'Describe what you want to do and any constraints.' : mode === 'ask' ? 'Ask this seat a question' : 'What needs deciding?'}
          rows={3}
          className="block w-full resize-none bg-transparent px-3.5 py-2.5 leading-relaxed outline-none placeholder:text-faint"
        />
        <div className="flex items-center justify-between gap-3 px-2.5 pb-2.5">
          <IdentityField inline value={by} onChange={setBy} error={identityError} />
          <Button type="submit" variant="primary" size="sm" disabled={running || !seat || !text.trim() || !validIdentity(by)}>
            {running && <LoaderCircle size={14} className="animate-spin" aria-hidden />}
            {running ? 'Waiting for the seat…' : mode === 'ask' ? 'Ask' : 'Ask for a decision'}
          </Button>
        </div>
      </form>
      <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[12px] text-muted">
        <span>
          Seats read this workspace and answer. Here they cannot change files, run commands or use MCP servers.
        </span>
        <button
          type="button"
          disabled={!ready || !text.trim()}
          title="Starts a build with this text. Builds can change files and use the MCP servers you picked in Settings."
          onClick={() => start('build', text)}
          className={cn(inlineLink, 'inline-flex items-center gap-1 disabled:pointer-events-none disabled:opacity-45')}
        >
          <Hammer size={12} aria-hidden /> Build this instead
        </button>
      </p>
    </div>
  )
}

function FreezeDialog({
  ws,
  room,
  fromMessage,
  onClose,
}: {
  ws: string
  room: Room
  fromMessage: string
  onClose: () => void
}) {
  const queries = useQueryClient()
  const [by, setBy, error, remember] = useIdentity()
  const [title, setTitle] = useState('')
  const [supersedes, setSupersedes] = useState('')
  const freeze = useMutation({
    mutationFn: () =>
      unwrap<{ task: { id: string } }>(
        relay().freezeRoom({
          workspace: ws,
          id: room.id,
          by,
          fromMessage,
          ...(title ? { title } : {}),
          ...(supersedes ? { supersedes } : {}),
        }),
      ),
    onSuccess: () => {
      remember()
      void queries.invalidateQueries({ queryKey: [ws] })
    },
  })
  return (
    <Dialog
      open
      onClose={onClose}
      title="Freeze plan"
      description="Adopts this reply as the plan of a new task in this Room. The task then builds like any other."
    >
      <p className="rounded-md bg-subtle px-3.5 py-2.5 text-muted">
        Reply <span className="font-mono text-[12px] text-foreground">{shortId(fromMessage)}</span>
      </p>
      <Field label="Task title" hint="Empty: the first line of the plan.">
        <Input value={title} onChange={(e) => setTitle(e.target.value)} />
      </Field>
      <Field label="Replaces plan" hint="Only when revising: the id of the plan artifact this one replaces.">
        <Input value={supersedes} onChange={(e) => setSupersedes(e.target.value)} className="font-mono text-[12px]" />
      </Field>
      <IdentityField value={by} onChange={setBy} error={error} />
      <ErrorBox error={freeze.error} />
      {freeze.data ? (
        <div className="flex items-center justify-between gap-3 rounded-md bg-done/12 px-3.5 py-2.5">
          <span className="text-done">Frozen. The task is ready to continue.</span>
          <Link
            to="/w/$ws/tasks/$task"
            params={{ ws, task: freeze.data.task.id }}
            className={inlineLink}
            onClick={onClose}
          >
            Open task
          </Link>
        </div>
      ) : (
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" disabled={!validIdentity(by) || freeze.isPending} onClick={() => freeze.mutate()}>
            Freeze as human:{by || '…'}
          </Button>
        </div>
      )}
    </Dialog>
  )
}

function CloseDialog({ ws, room, open, onClose }: { ws: string; room: Room; open: boolean; onClose: () => void }) {
  const queries = useQueryClient()
  const [typed, setTyped] = useState('')
  const close = useMutation({
    mutationFn: () => unwrap(relay().closeRoom({ workspace: ws, id: room.id })),
    onSuccess: () => {
      void queries.invalidateQueries({ queryKey: [ws] })
      onClose()
    },
  })
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Close Room"
      description="The feed stays readable and its tasks are untouched. Nothing new can be asked in a closed Room."
    >
      <Field label={`Type "${room.name}" to confirm`}>
        <Input value={typed} onChange={(e) => setTyped(e.target.value)} />
      </Field>
      <ErrorBox error={close.error} />
      <div className="flex justify-end gap-2">
        <Button variant="ghost" onClick={onClose}>
          Cancel
        </Button>
        <Button variant="danger" disabled={typed !== room.name || close.isPending} onClick={() => close.mutate()}>
          Close {room.name}
        </Button>
      </div>
    </Dialog>
  )
}
