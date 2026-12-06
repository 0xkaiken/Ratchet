import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, Outlet, createFileRoute, useNavigate } from '@tanstack/react-router'
import {
  Activity,
  Bot,
  Check,
  ChevronsUpDown,
  CircleCheckBig,
  CircleUserRound,
  FolderClosed,
  FolderOpen,
  History,
  LayoutDashboard,
  ListChecks,
  LoaderCircle,
  type LucideIcon,
  MessagesSquare,
  Plus,
  Settings as SettingsIcon,
  Users,
  X,
} from 'lucide-react'
import { useMemo, useState } from 'react'

import {
  type Settings,
  type SidecarInfo,
  type SidecarState,
  type WorkspaceInfo,
  identity as identitySchema,
} from '../../../shared/ipc'
import { AskDialog, BuildDialog, DiscussDialog, NewRoomDialog } from '@/components/actions'
import { Detail, Empty, ErrorBox, StateBadge, inlineLink } from '@/components/common'
import { START, StartContext, type StartKind } from '@/components/start'
import { Button, buttonVariants } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Menu, MenuItem, MenuLabel, MenuSeparator } from '@/components/ui/menu'
import { operationLabel } from '@/lib/labels'
import { useOperations, useSettings, useStatus } from '@/lib/queries'
import { relay, unwrap, useEventInvalidation, useSidecarState } from '@/lib/relay'
import { cn } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws')({ component: WorkspaceLayout })

const STATE_DOT: Record<SidecarState, string> = {
  starting: 'bg-progress',
  ready: 'bg-done',
  restarting: 'bg-attention',
  stopped: 'bg-faint',
  failed: 'bg-failed',
}

interface NavItem {
  to: string
  label: string
  icon: LucideIcon
  exact?: boolean
}

/** The sidebar, grouped by what the screens are for. */
const NAV: { label?: string; items: NavItem[] }[] = [
  { items: [{ to: '/w/$ws', label: 'Overview', icon: LayoutDashboard, exact: true }] },
  {
    label: 'Work',
    items: [
      { to: '/w/$ws/tasks', label: 'Tasks', icon: ListChecks },
      { to: '/w/$ws/approvals', label: 'Approvals', icon: CircleCheckBig },
    ],
  },
  {
    label: 'Collaborate',
    items: [
      { to: '/w/$ws/rooms', label: 'Rooms', icon: Users },
      { to: '/w/$ws/discussions', label: 'Discussions', icon: MessagesSquare },
    ],
  },
  { label: 'History', items: [{ to: '/w/$ws/runs', label: 'Runs', icon: History }] },
]

const FOOTER: NavItem[] = [
  { to: '/w/$ws/agents', label: 'Agents', icon: Bot },
  { to: '/w/$ws/settings', label: 'Settings', icon: SettingsIcon },
]

const navLink =
  'flex h-8 items-center gap-2.5 rounded-md px-2.5 text-muted hover:bg-foreground/5 hover:text-foreground focus-visible:outline-2 focus-visible:outline-accent'

type DialogName = StartKind | 'engine' | 'activity' | 'profile' | null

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
  const identity = useSettings().data?.identity ?? null
  const [dialog, setDialog] = useState<DialogName>(null)
  const close = () => setDialog(null)
  // Each prefilled build is a fresh dialog, so its text is not carried over.
  const [prefill, setPrefill] = useState({ seed: 0, prompt: '' })
  const start = useMemo(
    () => ({
      start: (kind: StartKind, prompt?: string) => {
        if (kind === 'build' && prompt) setPrefill((last) => ({ seed: last.seed + 1, prompt }))
        setDialog(kind)
      },
      ready,
    }),
    [ready],
  )

  const link = ({ to, label, icon: Icon, exact }: NavItem) => (
    <Link
      key={to}
      to={to as never}
      params={{ ws } as never}
      activeOptions={{ exact: exact ?? false }}
      className={navLink}
      activeProps={{ className: 'bg-foreground/7 font-medium text-foreground' }}
    >
      <Icon size={15} aria-hidden /> {label}
      {label === 'Approvals' && approvals > 0 && (
        <span className="ml-auto rounded-full bg-attention/16 px-1.5 text-[11px] font-semibold text-attention tabular-nums">
          {approvals}
        </span>
      )}
    </Link>
  )

  return (
    <StartContext value={start}>
      <div className="grid h-full grid-cols-[232px_minmax(0,1fr)] grid-rows-[40px_minmax(0,1fr)]">
        <header className="titlebar app-drag col-span-2 flex items-center gap-2">
          <div className="app-no-drag">
            <WorkspaceSwitcher current={ws} workspaces={workspaces.data ?? []} name={workspace?.name} />
          </div>
          <div className="app-no-drag ml-auto flex items-center gap-1">
            <button
              type="button"
              data-testid="profile"
              onClick={() => setDialog('profile')}
              title="The name your approvals and Room messages are recorded under"
              className={cn(buttonVariants({ variant: 'ghost', size: 'sm' }), 'max-w-48')}
            >
              <CircleUserRound size={14} className="shrink-0" aria-hidden />
              <span className="truncate">{identity ? `human:${identity}` : 'Set your name'}</span>
            </button>
            <button
              type="button"
              data-testid="operations"
              onClick={() => setDialog('activity')}
              className={cn(buttonVariants({ variant: 'ghost', size: 'sm' }), running > 0 && 'text-progress')}
            >
              {running > 0 ? (
                <LoaderCircle size={14} className="animate-spin" aria-hidden />
              ) : (
                <Activity size={14} aria-hidden />
              )}
              {running > 0 ? `${running} running` : 'Activity'}
            </button>
          </div>
        </header>

        <nav aria-label="Workspace" className="flex min-h-0 flex-col gap-4 overflow-y-auto px-2.5 pt-1 pb-2.5">
          <Menu
            label="Start something new"
            trigger={{
              disabled: !ready,
              className: cn(buttonVariants({ variant: 'primary' }), 'w-full justify-start gap-2 px-2.5'),
              children: (
                <>
                  <Plus size={15} aria-hidden /> New
                </>
              ),
            }}
            className="w-[340px]"
          >
            {(closeMenu) =>
              START.map((item) => (
                <MenuItem
                  key={item.kind}
                  icon={item.icon}
                  title={item.title}
                  hint={item.hint}
                  onSelect={() => {
                    closeMenu()
                    setDialog(item.kind)
                  }}
                />
              ))
            }
          </Menu>
          {NAV.map((group, index) => (
            <div key={group.label ?? index} className="flex flex-col gap-0.5">
              {group.label && <p className="px-2.5 pb-1 text-[12px] text-faint">{group.label}</p>}
              {group.items.map(link)}
            </div>
          ))}
          <div className="mt-auto flex flex-col gap-0.5">
            {FOOTER.map(link)}
            <div className="mt-1.5 border-t border-border pt-1.5">
              <button
                type="button"
                data-testid="sidecar-state"
                data-state={state}
                onClick={() => setDialog('engine')}
                className={cn(navLink, 'w-full')}
                title="The workspace engine: the relay process this window talks to"
              >
                <span className="flex size-[15px] items-center justify-center" aria-hidden>
                  <span className={cn('size-2 rounded-full', STATE_DOT[state])} />
                </span>
                Engine {state}
              </button>
            </div>
          </div>
        </nav>

        <main className="min-w-0 overflow-auto rounded-tl-lg border-t border-l border-border bg-surface px-8 py-7">
          {ready ? <Outlet /> : <NotReady state={state} onDetails={() => setDialog('engine')} />}
        </main>

        <AskDialog ws={ws} open={dialog === 'ask'} onClose={close} />
        <BuildDialog
          key={prefill.seed}
          ws={ws}
          open={dialog === 'build'}
          onClose={close}
          initialPrompt={prefill.prompt}
        />
        <NewRoomDialog ws={ws} open={dialog === 'room'} onClose={close} />
        <DiscussDialog ws={ws} open={dialog === 'discuss'} onClose={close} />
        <EngineDialog ws={ws} open={dialog === 'engine'} onClose={close} />
        <ActivityDialog ws={ws} open={dialog === 'activity'} onClose={close} />
        {dialog === 'profile' && <ProfileDialog saved={identity} onClose={close} />}
      </div>
    </StartContext>
  )
}

/** The open workspaces, a way to another one, and closing this one. */
function WorkspaceSwitcher({
  current,
  workspaces,
  name,
}: {
  current: string
  workspaces: WorkspaceInfo[]
  name: string | undefined
}) {
  const navigate = useNavigate()
  const queries = useQueryClient()
  const closeWorkspace = useMutation({
    mutationFn: () => unwrap(relay().closeWorkspace({ workspace: current })),
    onSuccess: async () => {
      await queries.invalidateQueries({ queryKey: ['workspaces'] })
      await navigate({ to: '/' })
    },
  })
  return (
    <Menu
      label="Workspaces"
      className="w-72"
      trigger={{
        className: cn(buttonVariants({ variant: 'ghost', size: 'sm' }), 'max-w-64 gap-2 text-foreground'),
        children: (
          <>
            <FolderClosed size={14} className="shrink-0 text-muted" aria-hidden />
            <span className="truncate font-semibold">{name ?? 'Workspace'}</span>
            <ChevronsUpDown size={13} className="shrink-0 text-faint" aria-hidden />
          </>
        ),
      }}
    >
      {(close) => (
        <>
          <MenuLabel>Open workspaces</MenuLabel>
          {workspaces.map((workspace) => (
            <MenuItem
              key={workspace.key}
              title={workspace.name}
              hint={workspace.path}
              trailing={
                workspace.key === current ? <Check size={14} className="mt-0.5 shrink-0 text-muted" aria-hidden /> : null
              }
              onSelect={() => {
                close()
                void navigate({ to: '/w/$ws', params: { ws: workspace.key } })
              }}
            />
          ))}
          <MenuSeparator />
          <MenuItem
            icon={FolderOpen}
            title="Open another workspace"
            onSelect={() => {
              close()
              void navigate({ to: '/' })
            }}
          />
          <MenuItem
            icon={X}
            title="Close this workspace"
            hint="Stops its engine. The ledger stays on disk."
            disabled={closeWorkspace.isPending}
            onSelect={() => {
              close()
              closeWorkspace.mutate()
            }}
          />
        </>
      )}
    </Menu>
  )
}

const NOT_READY: Record<Exclude<SidecarState, 'ready'>, { title: string; body: string }> = {
  starting: { title: 'Starting the workspace engine', body: 'This usually takes a moment.' },
  restarting: { title: 'Restarting the workspace engine', body: 'It stopped unexpectedly and is coming back.' },
  stopped: { title: 'The workspace engine is stopped', body: 'Restart it from the engine details.' },
  failed: {
    title: 'The workspace engine could not start',
    body: 'Its last output is in the engine details, where you can also restart it.',
  },
}

function NotReady({ state, onDetails }: { state: SidecarState; onDetails: () => void }) {
  if (state === 'ready') return null
  const { title, body } = NOT_READY[state]
  return (
    <div className="max-w-xl">
      <Empty
        icon={state === 'failed' || state === 'stopped' ? Activity : LoaderCircle}
        title={title}
        action={<Button onClick={onDetails}>Engine details</Button>}
      >
        {body}
      </Empty>
    </div>
  )
}

function EngineDialog({ ws, open, onClose }: { ws: string; open: boolean; onClose: () => void }) {
  const info = useQuery({
    queryKey: ['sidecar', ws],
    queryFn: () => unwrap<SidecarInfo>(relay().sidecarInfo({ workspace: ws })),
    enabled: open,
    refetchInterval: open ? 1_000 : false,
  })
  const restart = useMutation({ mutationFn: () => unwrap(relay().restartSidecar({ workspace: ws })) })
  const data = info.data
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Workspace engine"
      description="The relay process this window talks to. Each open workspace runs its own."
      className="w-[min(720px,calc(100vw-32px))]"
    >
      {data && (
        <dl className="grid grid-cols-5 gap-4 rounded-md bg-subtle px-3.5 py-3">
          <Detail label="State">
            <StateBadge state={data.state} />
          </Detail>
          <Detail label="Version">
            <span className="font-mono text-[12px]">{data.version ?? 'unknown'}</span>
          </Detail>
          <Detail label="Ledger schema">
            <span className="font-mono text-[12px]">{data.schemaVersion ?? 'unknown'}</span>
          </Detail>
          <Detail label="Process and port">
            <span className="font-mono text-[12px]">
              {data.pid ?? 'none'} : {data.port ?? 'none'}
            </span>
          </Detail>
          <Detail label="Restarts">
            <span className="font-mono text-[12px]">{data.restarts}</span>
          </Detail>
        </dl>
      )}
      <div className="flex flex-col gap-1.5">
        <p className="text-[12px] font-medium">Last output</p>
        <pre className="max-h-64 overflow-auto rounded-md border border-border bg-background p-3 font-mono text-[12px] leading-relaxed">
          {data?.log.length ? data.log.join('\n') : 'No output yet.'}
        </pre>
      </div>
      <ErrorBox error={restart.error ?? info.error} />
      <div className="flex justify-end">
        <Button disabled={restart.isPending} onClick={() => restart.mutate()}>
          {restart.isPending ? 'Restarting…' : 'Restart engine'}
        </Button>
      </div>
    </Dialog>
  )
}

/** The name recorded with approvals, freezes and Room messages. */
function ProfileDialog({ saved, onClose }: { saved: string | null; onClose: () => void }) {
  const queries = useQueryClient()
  const [name, setName] = useState(saved ?? '')
  const valid = name === '' || identitySchema.safeParse(name).success
  const save = useMutation({
    mutationFn: () => unwrap<Settings>(relay().setSettings({ identity: name || null })),
    onSuccess: (next) => {
      queries.setQueryData(['settings'], next)
      onClose()
    },
  })
  return (
    <Dialog
      open
      onClose={onClose}
      title="Your name"
      description="Recorded with everything you approve, freeze or ask in a Room. Saved on this computer, for every workspace."
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault()
          if (valid) save.mutate()
        }}
      >
        <div className="flex flex-col gap-1.5">
          <span
            className={cn(
              'flex h-8 items-center rounded-md border border-border-strong bg-surface transition-colors focus-within:border-accent focus-within:outline-2 focus-within:outline-accent/30 hover:border-faint',
              !valid && 'border-failed',
            )}
          >
            <span className="pl-2.5 font-mono text-[12px] text-muted">human:</span>
            <input
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder="your-name"
              aria-label="Your name"
              aria-invalid={!valid}
              name="profile-name"
              autoFocus
              className="h-full min-w-0 flex-1 bg-transparent pr-2.5 font-mono text-[12px] outline-none placeholder:text-faint"
            />
          </span>
          <span className={cn('text-[12px]', valid ? 'text-muted' : 'text-failed')}>
            {valid
              ? 'One word. Leave it empty to type a name each time instead.'
              : 'One word: no spaces or colons.'}
          </span>
        </div>
        <ErrorBox error={save.error} />
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={!valid || save.isPending}>
            Save name
          </Button>
        </div>
      </form>
    </Dialog>
  )
}

function ActivityDialog({ ws, open, onClose }: { ws: string; open: boolean; onClose: () => void }) {
  const operations = useOperations(ws)
  const listed = [...(operations.data ?? [])].reverse()
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Activity"
      description="Work started from this window since the engine started, newest first."
    >
      {listed.length === 0 ? (
        <Empty>Nothing has been started yet.</Empty>
      ) : (
        <ul className="divide-y divide-border overflow-hidden rounded-md border border-border">
          {listed.map((op) => (
            <li key={op.operation_id} className="flex min-h-10 items-center gap-3 px-3 py-1.5">
              <span className="font-medium" title={op.kind}>
                {operationLabel(op.kind)}
              </span>
              <StateBadge state={op.status} />
              {op.error && (
                <span className="min-w-0 flex-1 truncate text-failed" title={op.error.message}>
                  {op.error.message}
                </span>
              )}
              {op.task_id && (
                <Link
                  to="/w/$ws/tasks/$task"
                  params={{ ws, task: op.task_id }}
                  className={cn(inlineLink, 'ml-auto shrink-0')}
                  onClick={onClose}
                >
                  Open task
                </Link>
              )}
            </li>
          ))}
        </ul>
      )}
    </Dialog>
  )
}
