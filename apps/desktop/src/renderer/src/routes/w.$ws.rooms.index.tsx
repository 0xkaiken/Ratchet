import { Link, createFileRoute } from '@tanstack/react-router'
import { useState } from 'react'

import { NewRoomDialog } from '@/components/actions'
import { Empty, ErrorBox, List, Loading, PageHeader, StateBadge, When } from '@/components/common'
import { Button } from '@/components/ui/button'
import { useRooms } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/rooms/')({ component: Rooms })

function Rooms() {
  const { ws } = Route.useParams()
  const rooms = useRooms(ws)
  const [creating, setCreating] = useState(false)
  if (rooms.isPending) return <Loading />
  if (rooms.isError) return <ErrorBox error={rooms.error} />
  return (
    <div className="flex max-w-5xl flex-col gap-4">
      <PageHeader
        title="Rooms"
        actions={
          <Button variant="primary" onClick={() => setCreating(true)}>
            New Room
          </Button>
        }
      />
      {rooms.data.length === 0 ? (
        <Empty>No Rooms yet.</Empty>
      ) : (
        <List>
          {rooms.data.map(({ room, current }) => (
            <li key={room.id}>
              <Link
                to="/w/$ws/rooms/$room"
                params={{ ws, room: room.id }}
                className="flex h-9 items-center gap-3 px-3 hover:bg-background"
              >
                <span className="flex-1 truncate font-medium">{room.name}</span>
                {current && <span className="text-accent">current</span>}
                <When at={room.created_at} />
                <StateBadge state={room.status} />
              </Link>
            </li>
          ))}
        </List>
      )}
      <NewRoomDialog ws={ws} open={creating} onClose={() => setCreating(false)} />
    </div>
  )
}
