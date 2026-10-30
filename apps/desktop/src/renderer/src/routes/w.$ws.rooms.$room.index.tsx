import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Link, createFileRoute } from '@tanstack/react-router'
import { useState } from 'react'

import { Empty, ErrorBox, Id, Loading, PageHeader, Section, StateBadge, Text, When } from '@/components/common'
import { IdentityField, useIdentity, validIdentity } from '@/components/identity'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Field, Input, Select, Textarea } from '@/components/ui/field'
import { useAgents, useOperation, useRoom } from '@/lib/queries'
import { relay, unwrap } from '@/lib/relay'
import type { FeedEntry, Room } from '@/lib/types'
import { cn } from '@/lib/utils'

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
    <div className="flex h-full flex-col gap-4">
      <PageHeader
        title={data.name}
        meta={
          <>
            Room <Id id={data.id} /> <StateBadge state={data.status} />
          </>
        }
        actions={
          <>
            <Link to="/w/$ws/rooms/$room/graph" params={{ ws, room: id }}>
              <Button>Graph</Button>
            </Link>
            {open && (
              <Button variant="danger" onClick={() => setClosing(true)}>
                Close Room…
              </Button>
            )}
          </>
        }
      />
      <div className="grid min-h-0 flex-1 grid-cols-[1fr_320px] gap-6">
        <Section title={`Feed · ${feed.length}`}>
          <Feed entries={feed} onFreeze={open ? setFreezeFrom : undefined} />
        </Section>
        <aside className="flex flex-col gap-6">
          <Seats ws={ws} room={data} />
          {open ? <SeatRequest ws={ws} room={data} /> : <Empty>This Room is closed; its feed stays readable.</Empty>}
        </aside>
      </div>
      {freezeFrom && (
        <FreezeDialog ws={ws} room={data} fromMessage={freezeFrom} onClose={() => setFreezeFrom(null)} />
      )}
      <CloseDialog ws={ws} room={data} open={closing} onClose={() => setClosing(false)} />
    </div>
  )
}

function Feed({ entries, onFreeze }: { entries: FeedEntry[]; onFreeze?: (messageId: string) => void }) {
  if (entries.length === 0) return <Empty>The feed is empty.</Empty>
  return (
    <ol className="flex flex-col gap-2" data-testid="room-feed">
      {entries.map((entry) => {
        const messageId = entry.entry_id.startsWith('message:') ? entry.entry_id.slice('message:'.length) : null
        return (
          <li
            key={entry.entry_id}
            className={cn(
              'rounded-md border border-border bg-surface px-3 py-2',
              entry.origin === 'event' && 'border-dashed bg-transparent',
            )}
          >
            <div className="flex flex-wrap items-center gap-2 text-[12px] text-muted">
              <span className="font-mono">#{entry.sequence}</span>
              <span className="font-mono text-foreground">{entry.kind}</span>
              <span>
                {entry.sender ?? '—'}
                {entry.recipient && ` → ${entry.recipient}`}
              </span>
              <span className="ml-auto">
                <When at={entry.at} />
              </span>
            </div>
            <Text className="mt-1">{entry.text}</Text>
            {(entry.references.length > 0 || (messageId && onFreeze)) && (
              <div className="mt-1 flex flex-wrap items-center gap-1">
                {entry.references.map((ref) => (
                  <span key={ref} className="rounded border border-border px-1 font-mono text-[11px] text-muted">
                    {ref}
                  </span>
                ))}
                {messageId && onFreeze && entry.kind === 'clarification_response' && (
                  <button
                    type="button"
                    className="ml-auto text-[12px] text-accent hover:underline"
                    onClick={() => onFreeze(messageId)}
                  >
                    Freeze this plan…
                  </button>
                )}
              </div>
            )}
          </li>
        )
      })}
    </ol>
  )
}

function Seats({ ws, room }: { ws: string; room: Room }) {
  const agents = useAgents(ws)
  const queries = useQueryClient()
  const [role, setRole] = useState('')
  const [agent, setAgent] = useState('')
  const bind = useMutation({
    mutationFn: () => unwrap(relay().bindSeat({ workspace: ws, id: room.id, role: role as never, agent })),
    onSuccess: () => {
      setRole('')
      void queries.invalidateQueries({ queryKey: [ws] })
    },
  })
  return (
    <Section title="Seats">
      <ul className="flex flex-col gap-1">
        {room.members.map((seat) => (
          <li key={seat.role} className="flex items-center gap-2">
            <span className="font-mono">@{seat.role}</span>
            <span className="text-muted">→ {seat.agent}</span>
          </li>
        ))}
      </ul>
      {room.status === 'open' && (
        <form
          className="flex gap-1"
          onSubmit={(event) => {
            event.preventDefault()
            bind.mutate()
          }}
        >
          <Input value={role} onChange={(e) => setRole(e.target.value)} placeholder="role" aria-label="Seat role" />
          <Select value={agent} onChange={(e) => setAgent(e.target.value)} aria-label="Seat agent">
            <option value="">agent</option>
            {agents.data?.map((a) => (
              <option key={a.name}>{a.name}</option>
            ))}
          </Select>
          <Button type="submit" size="sm" disabled={!role || !agent || bind.isPending}>
            Bind
          </Button>
        </form>
      )}
      <ErrorBox error={bind.error} />
    </Section>
  )
}

/** Ask a seat, or ask the planner for a canonical decision. */
function SeatRequest({ ws, room }: { ws: string; room: Room }) {
  const [mode, setMode] = useState<'ask' | 'decide'>('ask')
  const [target, setTarget] = useState(room.members[0]?.role ?? 'planner')
  const [text, setText] = useState('')
  const [by, setBy, identityError] = useIdentity()
  const ask = useOperation('startRoomAsk')
  const decide = useOperation('startRoomDecide')
  const running = ask.isPending || decide.isPending
  const last = mode === 'ask' ? ask : decide
  const decision =
    mode === 'decide' && decide.data?.status === 'succeeded'
      ? (decide.data.result as { decision: { id: string; statement: string } | null }).decision
      : undefined
  return (
    <Section title={mode === 'ask' ? 'Ask a seat' : 'Ask for a decision'}>
      <div className="flex gap-1">
        {(['ask', 'decide'] as const).map((m) => (
          <Button key={m} size="sm" variant={mode === m ? 'primary' : 'secondary'} onClick={() => setMode(m)}>
            {m === 'ask' ? 'Ask' : 'Decide'}
          </Button>
        ))}
      </div>
      <form
        className="flex flex-col gap-2"
        onSubmit={(event) => {
          event.preventDefault()
          const base = { workspace: ws, by, room: room.id }
          if (mode === 'ask') ask.mutate({ ...base, target: `@${target}`, prompt: text }, { onSuccess: () => setText('') })
          else decide.mutate({ ...base, target: '@planner', question: text }, { onSuccess: () => setText('') })
        }}
      >
        {mode === 'ask' ? (
          <Field label="Seat">
            <Select value={target} onChange={(e) => setTarget(e.target.value)} name="seat">
              {room.members.map((seat) => (
                <option key={seat.role} value={seat.role}>
                  @{seat.role}
                </option>
              ))}
            </Select>
          </Field>
        ) : (
          <p className="text-muted">Decisions come from the @planner seat only.</p>
        )}
        <Field label={mode === 'ask' ? 'Question' : 'Consequential question'}>
          <Textarea value={text} onChange={(e) => setText(e.target.value)} name="question" />
        </Field>
        <IdentityField value={by} onChange={setBy} error={identityError} />
        <Button type="submit" variant="primary" disabled={running || !text.trim() || !validIdentity(by)}>
          {running ? 'Waiting for the seat…' : mode === 'ask' ? 'Ask' : 'Ask for a decision'}
        </Button>
      </form>
      <ErrorBox error={last.error} />
      {last.data?.status === 'failed' && <ErrorBox error={last.data.error} />}
      {decision === null && (
        <ErrorBox
          error={{
            code: 'no_decision',
            message: 'The reply did not carry a valid relay.room_decision.v1 object; nothing was promoted.',
          }}
        />
      )}
      {decision && (
        <Link
          to="/w/$ws/decisions/$id"
          params={{ ws, id: decision.id }}
          className="rounded-md border border-done px-3 py-2 text-done hover:underline"
        >
          Decision {decision.id.slice(0, 8)}: {decision.statement}
        </Link>
      )}
    </Section>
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
  const [by, setBy, error] = useIdentity()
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
    onSuccess: () => void queries.invalidateQueries({ queryKey: [ws] }),
  })
  return (
    <Dialog open onClose={onClose} title="Freeze plan">
      <p>
        Adopt the planner reply <span className="font-mono">{fromMessage.slice(0, 8)}</span> as the canonical plan of a
        new Room task.
      </p>
      <Field label="Task title" hint="Empty: the plan's first line.">
        <Input value={title} onChange={(e) => setTitle(e.target.value)} />
      </Field>
      <Field label="Supersedes plan artifact" hint="Only when revising: the canonical tip's id.">
        <Input value={supersedes} onChange={(e) => setSupersedes(e.target.value)} />
      </Field>
      <IdentityField value={by} onChange={setBy} error={error} />
      <div className="flex justify-end gap-2">
        <Button onClick={onClose}>Cancel</Button>
        <Button variant="primary" disabled={!validIdentity(by) || freeze.isPending} onClick={() => freeze.mutate()}>
          Freeze as human:{by || '…'}
        </Button>
      </div>
      <ErrorBox error={freeze.error} />
      {freeze.data && (
        <Link
          to="/w/$ws/tasks/$task"
          params={{ ws, task: freeze.data.task.id }}
          className="text-accent hover:underline"
          onClick={onClose}
        >
          Frozen. Open task {freeze.data.task.id.slice(0, 8)} (next: Continue).
        </Link>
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
    <Dialog open={open} onClose={onClose} title="Close Room">
      <p>Closing keeps the feed and does not change its tasks. Type the Room's name to confirm.</p>
      <Input value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={room.name} aria-label="Room name" />
      <div className="flex justify-end gap-2">
        <Button onClick={onClose}>Cancel</Button>
        <Button variant="danger" disabled={typed !== room.name || close.isPending} onClick={() => close.mutate()}>
          Close {room.name}
        </Button>
      </div>
      <ErrorBox error={close.error} />
    </Dialog>
  )
}
