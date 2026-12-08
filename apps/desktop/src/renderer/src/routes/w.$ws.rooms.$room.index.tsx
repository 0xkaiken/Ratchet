import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Link, createFileRoute } from '@tanstack/react-router'
import { Check, ChevronRight, Copy, GitFork, Hammer, LoaderCircle, MessagesSquare } from 'lucide-react'
import { type CSSProperties, useEffect, useRef, useState } from 'react'

import { ROLES } from '@/components/actions'
import {
  Empty,
  ErrorBox,
  Id,
  Loading,
  PageHeader,
  RoleOrb,
  StateBadge,
  Text,
  When,
  inlineLink,
  roleGlowColor,
} from '@/components/common'
import { IdentityField, useIdentity, validIdentity } from '@/components/identity'
import { Markdown } from '@/components/markdown'
import { ModelSelect } from '@/components/model-select'
import { useStart } from '@/components/start'
import { Button, buttonVariants } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Field, Input, Select } from '@/components/ui/field'
import { Segmented } from '@/components/ui/segmented'
import { feedKindLabel, humanize } from '@/lib/labels'
import { useAgents, useOperation, useRoom, useSettings } from '@/lib/queries'
import { ratchet, unwrap } from '@/lib/ratchet'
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
    <div className="-mx-8 -my-7 grid h-[calc(100%+56px)] min-h-[540px] grid-cols-[minmax(0,1fr)_272px]">
      {/* Open-canvas center conversation stage + edge-to-edge docked prismatic composer */}
      <div className="flex min-h-0 min-w-0 flex-col bg-surface">
        <div className="shrink-0 border-b border-border px-8 pt-6 pb-4">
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
                <Link to="/w/$ws/rooms/$room/graph" params={{ ws, room: id }} className={buttonVariants({ size: 'sm' })}>
                  <GitFork size={13} aria-hidden /> Plans and decisions
                </Link>
                {open && (
                  <Button variant="danger" size="sm" onClick={() => setClosing(true)}>
                    Close Room…
                  </Button>
                )}
              </>
            }
          />
        </div>

        <Feed entries={feed} onFreeze={open ? setFreezeFrom : undefined} />

        {open ? (
          <Composer key={data.id} ws={ws} room={data} />
        ) : (
          <p className="border-t border-border bg-well px-8 py-3.5 text-muted">
            This Room is closed. Its feed stays readable, and nothing new can be asked.
          </p>
        )}
      </div>

      {/* Full-height docked Seats rail: flush hairline-ruled woven strips, zero rounded card boxes */}
      <aside className="flex min-h-0 flex-col overflow-y-auto border-l border-border bg-background/80">
        <Seats key={data.id} ws={ws} room={data} />
      </aside>

      {freezeFrom && (
        <FreezeDialog ws={ws} room={data} fromMessage={freezeFrom} onClose={() => setFreezeFrom(null)} />
      )}
      <CloseDialog ws={ws} room={data} open={closing} onClose={() => setClosing(false)} />
    </div>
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
      className="rounded-sm p-1 text-faint opacity-0 transition-[opacity,color] duration-140 group-hover/message:opacity-100 hover:text-foreground focus-visible:opacity-100 focus-visible:outline-2 focus-visible:outline-accent"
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
    <span
      title={value}
      className="rounded-[4px] border border-border bg-well px-1.5 py-0.5 font-mono text-[11px] text-muted tabular-nums"
    >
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
      <div className="flex min-h-0 flex-1 items-center justify-center px-8 py-8">
        <div className="w-full max-w-md">
          <Empty icon={MessagesSquare} title="Nothing here yet">
            Ask a seat below. Questions, answers and decisions all land in this feed, in order.
          </Empty>
        </div>
      </div>
    )
  }
  return (
    <div ref={scroller} className="min-h-0 flex-1 overflow-y-auto px-8 py-5">
      <ol className="mx-auto flex max-w-4xl flex-col gap-4" data-testid="room-feed">
        {entries.map((entry) => {
          const messageId = entry.entry_id.startsWith('message:') ? entry.entry_id.slice('message:'.length) : null
          if (entry.origin === 'event') {
            return (
              <li
                key={entry.entry_id}
                className="flex items-center gap-3 py-0.5 text-[11.5px] text-faint"
                title={`#${entry.sequence} ${entry.kind}${entry.references.length ? `\n${entry.references.join('\n')}` : ''}`}
              >
                <span className="h-px flex-1 bg-border" aria-hidden />
                <span className="shrink-0 font-medium text-muted">{feedKindLabel(entry.kind)}</span>
                {entry.text.toLowerCase() !== feedKindLabel(entry.kind).toLowerCase() && (
                  <span className="max-w-[44ch] truncate text-faint">{entry.text}</span>
                )}
                <When at={entry.at} />
                <span className="h-px flex-1 bg-border" aria-hidden />
              </li>
            )
          }
          const isHuman = entry.sender?.startsWith('human:') ?? false
          if (isHuman) {
            return (
              <li
                key={entry.entry_id}
                className="group/message ml-auto flex max-w-[82%] flex-col gap-1.5 border-r-2 border-foreground/45 bg-elevated/70 px-4 py-3"
              >
                <div className="flex flex-wrap items-center gap-2 text-[12px]">
                  <RoleOrb name={entry.sender ?? 'human:user'} size="sm" />
                  <span className="font-semibold text-foreground">{entry.sender}</span>
                  {entry.recipient && <span className="text-muted">to {entry.recipient}</span>}
                  <span
                    className="rounded-[4px] border border-border bg-well px-1.5 py-px text-[11px] text-muted"
                    title={`#${entry.sequence} ${entry.kind}`}
                  >
                    {feedKindLabel(entry.kind)}
                  </span>
                  <span className="ml-auto flex items-center gap-1 pl-2">
                    <CopyText text={entry.text} />
                    <When at={entry.at} />
                  </span>
                </div>
                <Text className="leading-relaxed text-foreground/95">{entry.text}</Text>
              </li>
            )
          }
          return (
            <li key={entry.entry_id} className="group/message flex gap-3.5 py-1.5">
              <RoleOrb name={entry.sender ?? 'system'} />
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                  <span className="font-semibold text-foreground">{entry.sender ?? 'system'}</span>
                  {entry.recipient && <span className="text-[12px] text-muted">to {entry.recipient}</span>}
                  <span
                    className="rounded-[4px] border border-border bg-well px-1.5 py-px text-[11px] text-muted"
                    title={`#${entry.sequence} ${entry.kind}`}
                  >
                    {feedKindLabel(entry.kind)}
                  </span>
                  <span className="ml-auto flex items-center gap-1.5">
                    <CopyText text={entry.text} />
                    <When at={entry.at} />
                  </span>
                </div>
                <Markdown className="mt-2 max-w-[74ch]">{entry.text}</Markdown>
                {(entry.references.length > 0 || (messageId && onFreeze && entry.kind === 'clarification_response')) && (
                  <div className="mt-2.5 flex flex-wrap items-center gap-2">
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
    mutationFn: () => unwrap(ratchet().bindSeat({ workspace: ws, id: room.id, role: role as never, agent, model: model.trim() })),
    onSuccess: async () => {
      await queries.invalidateQueries({ queryKey: [ws] })
    },
  })
  return (
    <section className="flex min-w-0 flex-col">
      <div className="flex h-10 items-center justify-between border-b border-border px-4">
        <h2 className="flex items-center gap-2 text-[12px] font-medium text-muted">
          Seats
          <span className="font-mono text-[11px] text-faint tabular-nums">{room.members.length}</span>
        </h2>
      </div>
      {room.members.length === 0 ? (
        <div className="p-4">
          <Empty>No seats. Bind a role to an agent below.</Empty>
        </div>
      ) : (
        <ul className="divide-y divide-border border-b border-border">
          {room.members.map((seat) => (
            <li
              key={seat.role}
              style={{ '--strip-glow': roleGlowColor(seat.role) } as CSSProperties}
              className="plane-strip flex items-center gap-3 px-4 py-3.5"
            >
              <RoleOrb name={seat.role} size="lg" />
              <span className="min-w-0 flex-1">
                <span className="block truncate font-semibold tracking-[-0.01em] text-foreground" title={seat.role}>
                  {humanize(seat.role)}
                </span>
                <span className="mt-0.5 block truncate font-mono text-[11.5px] text-muted" title={seat.model}>
                  {seat.model ? `${seat.agent} · ${seat.model}` : seat.agent}
                </span>
              </span>
            </li>
          ))}
        </ul>
      )}
      {room.status === 'open' && (
        <details className="group border-b border-border px-4 py-3.5">
          <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 rounded-sm text-[12px] font-medium text-muted transition-colors duration-140 hover:text-foreground focus-visible:outline-2 focus-visible:outline-accent">
            <ChevronRight size={13} className="transition-transform duration-150 group-open:rotate-90" aria-hidden />
            Change who sits where
          </summary>
          <form
            className="mt-3 flex flex-col gap-2.5"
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
      <div className="px-4 pt-3">
        <ErrorBox error={bind.error} />
      </div>
    </section>
  )
}

const MODES = [
  { value: 'ask', label: 'Question' },
  { value: 'decide', label: 'Decision' },
] as const

/** Edge-to-edge docked bottom composer console crowned by a prismatic spectrum seam. */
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
    <div className="composer-seam shrink-0">
      {(last.error || last.data?.status === 'failed' || decision === null || decision) && (
        <div className="flex flex-col gap-2 border-b border-border px-8 py-2.5">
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
              className="border-l-2 border-done bg-done/10 px-3.5 py-2 text-done hover:underline"
            >
              Decision recorded: {decision.statement}
            </Link>
          )}
        </div>
      )}
      <form
        className="mx-auto max-w-4xl"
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
        <div className="flex flex-wrap items-center gap-2.5 border-b border-border/80 px-8 py-2">
          <Segmented
            label="Kind of request"
            value={mode}
            onChange={(value) => {
              setMode(value)
              setMessageModel('')
            }}
            options={MODES}
          />
          {mode === 'ask' ? (
            <>
              <span className="text-[12px] text-faint">to</span>
              <Select
                value={seat?.role ?? ''}
                onChange={(e) => {
                  setTarget(e.target.value)
                  setMessageModel('')
                }}
                name="seat"
                aria-label="Seat"
                className="h-7 w-44 text-[12.5px]"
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
          <label className="ml-auto flex w-56 max-w-full items-center gap-2 text-[12px] text-faint [&>div]:flex-1">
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
              className="h-7 text-[12.5px]"
            />
          </label>
        </div>
        {planning && (
          <p className="px-8 pt-2.5 text-[11.5px] font-medium text-faint">Plan with the Planner</p>
        )}
        <textarea
          value={text}
          onChange={(e) => setText(e.target.value)}
          name="question"
          aria-label={mode === 'ask' ? 'Question' : 'Question to decide'}
          placeholder={
            planning
              ? 'Describe what you want to do and any constraints.'
              : mode === 'ask'
                ? 'Ask this seat a question'
                : 'What needs deciding?'
          }
          rows={3}
          className="block w-full resize-none bg-transparent px-8 py-2.5 leading-relaxed text-foreground outline-none placeholder:text-faint"
        />
        <div className="flex items-center justify-between gap-3 px-8 pb-3">
          <IdentityField inline value={by} onChange={setBy} error={identityError} />
          <Button type="submit" variant="primary" size="sm" disabled={running || !seat || !text.trim() || !validIdentity(by)}>
            {running && <LoaderCircle size={14} className="animate-spin" aria-hidden />}
            {running ? 'Waiting for the seat…' : mode === 'ask' ? 'Ask' : 'Ask for a decision'}
          </Button>
        </div>
      </form>
      <div className="border-t border-border/70 bg-background/55 px-8 py-2">
        <p className="mx-auto flex max-w-4xl flex-wrap items-center gap-x-2.5 gap-y-1 text-[11.5px] text-faint">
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
        ratchet().freezeRoom({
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
      <p className="border-y border-border bg-well/70 px-3.5 py-2.5 text-muted">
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
        <div className="flex items-center justify-between gap-3 border-l-2 border-done bg-done/10 px-3.5 py-2.5">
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
        <div className="flex justify-end gap-2 border-t border-border pt-4">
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
    mutationFn: () => unwrap(ratchet().closeRoom({ workspace: ws, id: room.id })),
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
      <div className="flex justify-end gap-2 border-t border-border pt-4">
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
