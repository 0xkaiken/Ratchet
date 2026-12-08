import { Link, createFileRoute } from '@tanstack/react-router'
import { Plus, Users } from 'lucide-react'

import { Empty, ErrorBox, List, Loading, PageHeader, StateBadge, When, rowLink } from '@/components/common'
import { useStart } from '@/components/start'
import { Button } from '@/components/ui/button'
import { useRooms } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/rooms/')({ component: Rooms })

function Rooms() {
  const { ws } = Route.useParams()
  const rooms = useRooms(ws)
  const { start, ready } = useStart()
  if (rooms.isPending) return <Loading />
  if (rooms.isError) return <ErrorBox error={rooms.error} />
  return (
    <div className="flex max-w-5xl flex-col gap-6">
      <PageHeader
        title="Rooms"
        meta="Lasting spaces where each role has a seat. Ask a seat, record decisions, freeze a plan into a task."
        actions={
          <Button variant="primary" disabled={!ready} onClick={() => start('room')}>
            <Plus size={14} aria-hidden /> New Room
          </Button>
        }
      />
      {rooms.data.length === 0 ? (
        <Empty icon={Users} title="No Rooms yet">
          Create one to talk a problem through with your agents before anything is built.
        </Empty>
      ) : (
        <List>
          {rooms.data.map(({ room, current }) => (
            <li key={room.id}>
              <Link to="/w/$ws/rooms/$room" params={{ ws, room: room.id }} className={rowLink}>
                <span className="flex size-7 shrink-0 items-center justify-center rounded-lg border border-border bg-well text-muted">
                  <Users size={13} aria-hidden />
                </span>
                <span className="min-w-0 truncate font-medium text-foreground">{room.name}</span>
                {current && (
                  <span
                    className="rounded-full border border-accent/25 bg-accent/10 px-2 py-0.5 text-[11.5px] font-medium text-accent"
                    title="New work without a Room named goes here"
                  >
                    Current
                  </span>
                )}
                <span className="ml-auto text-[12px] text-muted tabular-nums">
                  {room.members.length} {room.members.length === 1 ? 'seat' : 'seats'}
                </span>
                <When at={room.created_at} className="w-24 text-right" />
                <span className="flex w-20 justify-end">
                  <StateBadge state={room.status} />
                </span>
              </Link>
            </li>
          ))}
        </List>
      )}
    </div>
  )
}
