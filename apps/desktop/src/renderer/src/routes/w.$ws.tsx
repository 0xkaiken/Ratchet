import { useMutation, useQuery } from '@tanstack/react-query'
import { Link, Outlet, createFileRoute } from '@tanstack/react-router'
import {
  Bot,
  CheckCheck,
  Hammer,
  History,
  LayoutDashboard,
  ListChecks,
  Loader,
  MessageCircleQuestion,
  MessagesSquare,
  Plus,
  Settings as SettingsIcon,
  Users,
} from 'lucide-react'
import { useState } from 'react'

import type { SidecarInfo, SidecarState, WorkspaceInfo } from '../../../shared/ipc'
import { AskDialog, BuildDialog, DiscussDialog, NewRoomDialog } from '@/components/actions'
import { ErrorBox, StateBadge } from '@/components/common'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { useOperations, useStatus } from '@/lib/queries'
import { relay, unwrap, useEventInvalidation, useSidecarState } from '@/lib/relay'
import { cn } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws')({ component: WorkspaceLayout })

const STATE_CLASS: Record<SidecarState, string> = {
  starting: 'bg-progress',
  ready: 'bg-done',
  restarting: 'bg-attention',
  stopped: 'bg-muted',
  failed: 'bg-failed',
}

const NAV = [
  { to: '/w/$ws', label: 'Overview', icon: LayoutDashboard, exact: true },
  { to: '/w/$ws/rooms', label: 'Rooms', icon: Users },
  { to: '/w/$ws/discussions', label: 'Discussions', icon: MessagesSquare },
  { to: '/w/$ws/tasks', label: 'Tasks', icon: ListChecks },
  { to: '/w/$ws/approvals', label: 'Approvals', icon: CheckCheck },
  { to: '/w/$ws/runs', label: 'Runs', icon: History },
  { to: '/w/$ws/agents', label: 'Agents', icon: Bot },
] as const

type DialogName = 'ask' | 'build' | 'room' | 'discuss' | 'sidecar' | 'ops' | null

function WorkspaceLayout() {
  const { ws } = Route.useParams()
  const workspaces = useQuery({
    queryKey: ['workspaces'],
    queryFn: () => unwrap<WorkspaceInfo[]>(relay().listWorkspaces()),
  })
  const workspace = workspaces.data?.find((w) => w.key === ws)
  const state = useSidecarState(ws, workspace?.state ?? 'starting')
  useEventInvalidation(ws)
  const ready = state === 'ready'
  const status = useStatus(ws)
  const operations = useOperations(ws)
  const running = operations.data?.filter((op) => op.status === 'running').length ?? 0
  const approvals = status.data?.tasks.filter((t) => t.state === 'approval_required').length ?? 0
  const [dialog, setDialog] = useState<DialogName>(null)
  const close = () => setDialog(null)

  return (
    <div className="grid h-full grid-cols-[208px_1fr] grid-rows-[44px_1fr]">
      <header className="col-span-2 flex items-center gap-3 border-b border-border bg-surface px-3">
        <Link to="/" className="font-medium hover:underline" title={workspace?.path}>
          {workspace?.name ?? 'Workspace'}
        </Link>
        <div className="ml-4 flex gap-1.5">
          <Button size="sm" disabled={!ready} onClick={() => setDialog('ask')}>
            <MessageCircleQuestion size={14} /> Ask
          </Button>
          <Button size="sm" disabled={!ready} onClick={() => setDialog('build')}>
            <Hammer size={14} /> Build
          </Button>
          <Button size="sm" disabled={!ready} onClick={() => setDialog('room')}>
            <Plus size={14} /> Room
          </Button>
          <Button size="sm" disabled={!ready} onClick={() => setDialog('discuss')}>
            <MessagesSquare size={14} /> Discuss
          </Button>
        </div>
        <div className="ml-auto flex items-center gap-3">
          <button
            type="button"
            className="flex items-center gap-1.5 text-muted hover:text-foreground"
            data-testid="operations"
            onClick={() => setDialog('ops')}
          >
            <Loader size={14} className={running ? 'animate-spin' : ''} /> {running} running
          </button>
          <button
            type="button"
            className="flex items-center gap-2 text-muted hover:text-foreground"
            data-testid="sidecar-state"
            data-state={state}
            onClick={() => setDialog('sidecar')}
          >
            <span className={cn('size-2 rounded-full', STATE_CLASS[state])} aria-hidden />
            {state}
          </button>
        </div>
      </header>
      <nav aria-label="Workspace" className="flex flex-col gap-0.5 border-r border-border p-2">
        {NAV.map(({ to, label, icon: Icon, ...rest }) => (
          <Link
            key={to}
            to={to}
            params={{ ws }}
            activeOptions={{ exact: 'exact' in rest }}
            className="flex h-8 items-center gap-2 rounded-md px-2 text-muted hover:bg-surface hover:text-foreground"
            activeProps={{ className: 'bg-surface font-medium text-foreground' }}
          >
            <Icon size={15} aria-hidden /> {label}
            {label === 'Approvals' && approvals > 0 && (
              <span className="ml-auto rounded bg-attention px-1.5 text-[11px] text-white">{approvals}</span>
            )}
          </Link>
        ))}
        <Link
          to="/w/$ws/settings"
          params={{ ws }}
          className="mt-auto flex h-8 items-center gap-2 rounded-md px-2 text-muted hover:bg-surface"
          activeProps={{ className: 'bg-surface font-medium text-foreground' }}
        >
          <SettingsIcon size={15} aria-hidden /> Settings
        </Link>
      </nav>
      <main className="overflow-auto p-6">{ready ? <Outlet /> : <NotReady state={state} />}</main>

      <AskDialog ws={ws} open={dialog === 'ask'} onClose={close} />
      <BuildDialog ws={ws} open={dialog === 'build'} onClose={close} />
      <NewRoomDialog ws={ws} open={dialog === 'room'} onClose={close} />
      <DiscussDialog ws={ws} open={dialog === 'discuss'} onClose={close} />
      <SidecarDialog ws={ws} open={dialog === 'sidecar'} onClose={close} />
      <OperationsDialog ws={ws} open={dialog === 'ops'} onClose={close} />
    </div>
  )
}

function NotReady({ state }: { state: SidecarState }) {
  return (
    <p className="text-muted">
      The workspace sidecar is <StateBadge state={state} />. Its details and log are behind the status in the top
      right.
    </p>
  )
}

function SidecarDialog({ ws, open, onClose }: { ws: string; open: boolean; onClose: () => void }) {
  const info = useQuery({
    queryKey: ['sidecar', ws],
    queryFn: () => unwrap<SidecarInfo>(relay().sidecarInfo({ workspace: ws })),
    enabled: open,
    refetchInterval: open ? 1_000 : false,
  })
  const restart = useMutation({ mutationFn: () => unwrap(relay().restartSidecar({ workspace: ws })) })
  const data = info.data
  return (
    <Dialog open={open} onClose={onClose} title="Workspace sidecar" className="w-[min(760px,calc(100vw-32px))]">
      {data && (
        <dl className="grid grid-cols-[140px_1fr] gap-x-3 gap-y-1">
          <dt className="text-muted">state</dt>
          <dd>
            <StateBadge state={data.state} />
          </dd>
          <dt className="text-muted">version</dt>
          <dd className="font-mono">{data.version ?? '—'}</dd>
          <dt className="text-muted">ledger schema</dt>
          <dd className="font-mono">{data.schemaVersion ?? '—'}</dd>
          <dt className="text-muted">pid · port</dt>
          <dd className="font-mono">
            {data.pid ?? '—'} · {data.port ?? '—'}
          </dd>
          <dt className="text-muted">restarts</dt>
          <dd className="font-mono">{data.restarts}</dd>
        </dl>
      )}
      <pre className="max-h-64 overflow-auto rounded-md border border-border bg-background p-2 font-mono text-[12px]">
        {data?.log.length ? data.log.join('\n') : '(no output)'}
      </pre>
      <div className="flex justify-end">
        <Button disabled={restart.isPending} onClick={() => restart.mutate()}>
          Restart sidecar
        </Button>
      </div>
      <ErrorBox error={restart.error ?? info.error} />
    </Dialog>
  )
}

function OperationsDialog({ ws, open, onClose }: { ws: string; open: boolean; onClose: () => void }) {
  const operations = useOperations(ws)
  const listed = [...(operations.data ?? [])].reverse()
  return (
    <Dialog open={open} onClose={onClose} title="Operations">
      {listed.length === 0 ? (
        <p className="text-muted">No operations started since the sidecar started.</p>
      ) : (
        <ul className="divide-y divide-border rounded-md border border-border">
          {listed.map((op) => (
            <li key={op.operation_id} className="flex items-center gap-3 px-3 py-2">
              <span className="font-mono">{op.kind}</span>
              <StateBadge state={op.status} />
              {op.task_id && (
                <Link
                  to="/w/$ws/tasks/$task"
                  params={{ ws, task: op.task_id }}
                  className="font-mono text-accent hover:underline"
                  onClick={onClose}
                >
                  task {op.task_id.slice(0, 8)}
                </Link>
              )}
              {op.error && <span className="truncate text-failed">{op.error.code}: {op.error.message}</span>}
            </li>
          ))}
        </ul>
      )}
    </Dialog>
  )
}
