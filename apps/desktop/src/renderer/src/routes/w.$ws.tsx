import { useQuery } from '@tanstack/react-query'
import { Link, Outlet, createFileRoute } from '@tanstack/react-router'
import {
  Bot,
  CheckCheck,
  History,
  LayoutDashboard,
  ListChecks,
  MessagesSquare,
  Settings as SettingsIcon,
  Users,
} from 'lucide-react'

import type { SidecarState, WorkspaceInfo } from '../../../shared/ipc'
import { cn } from '@/lib/utils'
import { relay, unwrap, useEventInvalidation, useSidecarState } from '@/lib/relay'

export const Route = createFileRoute('/w/$ws')({ component: WorkspaceLayout })

const STATE_CLASS: Record<SidecarState, string> = {
  starting: 'bg-progress',
  ready: 'bg-done',
  restarting: 'bg-attention',
  stopped: 'bg-muted',
  failed: 'bg-failed',
}

/** Planned screens (R8.5); shown so the shape of the app is visible. */
const NAV = [
  { label: 'Overview', icon: LayoutDashboard, ready: true },
  { label: 'Rooms', icon: Users, ready: false },
  { label: 'Discussions', icon: MessagesSquare, ready: false },
  { label: 'Tasks', icon: ListChecks, ready: false },
  { label: 'Approvals', icon: CheckCheck, ready: false },
  { label: 'Runs', icon: History, ready: false },
  { label: 'Agents', icon: Bot, ready: false },
]

function WorkspaceLayout() {
  const { ws } = Route.useParams()
  const workspaces = useQuery({
    queryKey: ['workspaces'],
    queryFn: () => unwrap<WorkspaceInfo[]>(relay().listWorkspaces()),
  })
  const workspace = workspaces.data?.find((w) => w.key === ws)
  const state = useSidecarState(ws, workspace?.state ?? 'starting')
  useEventInvalidation(ws)

  return (
    <div className="grid h-full grid-cols-[208px_1fr] grid-rows-[40px_1fr]">
      <header className="col-span-2 flex items-center justify-between border-b border-border bg-surface px-3">
        <Link to="/" className="font-medium hover:underline">
          {workspace?.name ?? 'Workspace'}
        </Link>
        <span className="flex items-center gap-2 text-muted" data-testid="sidecar-state" data-state={state}>
          <span className={cn('size-2 rounded-full', STATE_CLASS[state])} aria-hidden />
          {state}
        </span>
      </header>
      <nav aria-label="Workspace" className="flex flex-col gap-0.5 border-r border-border p-2">
        {NAV.map(({ label, icon: Icon, ready }) => (
          <span
            key={label}
            aria-disabled={!ready}
            className={cn(
              'flex h-8 items-center gap-2 rounded-md px-2',
              ready ? 'bg-background font-medium' : 'text-muted opacity-60',
            )}
          >
            <Icon size={15} aria-hidden /> {label}
          </span>
        ))}
        <span className="mt-auto flex h-8 items-center gap-2 rounded-md px-2 text-muted opacity-60">
          <SettingsIcon size={15} aria-hidden /> Settings
        </span>
      </nav>
      <main className="overflow-auto p-6">
        <Outlet />
      </main>
    </div>
  )
}
