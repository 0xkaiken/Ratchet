import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, Outlet, createFileRoute, useNavigate } from '@tanstack/react-router'
import {
  Activity,
  Bot,
  Check,
  ChevronsUpDown,
  CircleCheckBig,
  CircleUserRound,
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
import { type CSSProperties, useMemo, useState } from 'react'

import {
  type Settings,
  type SidecarInfo,
  type SidecarState,
  type WorkspaceInfo,
  identity as identitySchema,
} from '../../../shared/ipc'
import { AskDialog, BuildDialog, DiscussDialog, NewRoomDialog } from '@/components/actions'
import { Detail, Empty, ErrorBox, StateBadge, WorkspaceMonogram, inlineLink } from '@/components/common'
import { START, StartContext, type StartKind } from '@/components/start'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Menu, MenuItem, MenuLabel, MenuSeparator } from '@/components/ui/menu'
import { operationLabel } from '@/lib/labels'
import { useOperations, useSettings, useStatus } from '@/lib/queries'
import { ratchet, unwrap, useEventInvalidation, useSidecarState } from '@/lib/ratchet'
import { cn } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws')({ component: WorkspaceLayout })

const STATE_DOT: Record<SidecarState, string> = {
  starting: 'bg-progress',
  ready: 'bg-done shadow-[0_0_8px_color-mix(in_srgb,var(--state-done)_80%,transparent)]',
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
  'relative flex h-8.5 items-center gap-2.5 px-4 text-muted transition-[background-color,color] duration-140 hover:bg-foreground/[0.045] hover:text-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent'

type DialogName = StartKind | 'engine' | 'activity' | 'profile' | null

function WorkspaceLayout() {
  const { ws } = Route.useParams()
  const workspaces = useQuery({
    queryKey: ['workspaces'],
    queryFn: () => unwrap<WorkspaceInfo[]>(ratchet().listWorkspaces()),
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
      activeProps={{ className: 'nav-item-active' }}
    >
      <Icon size={14} aria-hidden /> {label}
      {label === 'Approvals' && approvals > 0 && (
        <span className="ml-auto rounded-[4px] border border-attention/35 bg-attention/15 px-1.5 py-px font-mono text-[11px] font-semibold text-attention tabular-nums">
          {approvals}
        </span>
      )}
    </Link>
  )

  return (
    <StartContext value={start}>
      <div className="grid h-dvh grid-cols-[244px_minmax(0,1fr)] overflow-hidden bg-surface">
        {/* Full-bleed edge-to-edge obsidian rail: twilight crown, flush command bands, docked footer */}
        <aside className="flex min-h-0 flex-col border-r border-border bg-background">
          <div className="rail-nebula relative shrink-0 border-b border-border">
            <div aria-hidden className="starfield pointer-events-none absolute inset-0" />
            <div className="app-drag relative z-10 flex h-11 items-center px-3.5">
              <div className="app-no-drag min-w-0 flex-1">
                <WorkspaceSwitcher current={ws} workspaces={workspaces.data ?? []} name={workspace?.name} />
              </div>
            </div>
            <div className="relative z-10 border-t border-border/75">
              <Menu
                label="Start something new"
                trigger={{
                  disabled: !ready,
                  className:
                    'plane-strip group flex h-10 w-full items-center gap-2.5 px-4 text-[13px] font-medium text-foreground select-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent disabled:pointer-events-none disabled:opacity-45',
                  children: (
                    <>
                      <Plus size={14} className="text-foreground" aria-hidden />
                      <span>New</span>
                      <span
                        aria-hidden
                        className="ml-auto font-mono text-[10.5px] tracking-wider text-faint transition-colors duration-140 group-hover:text-muted"
                      >
                        +
                      </span>
                    </>
                  ),
                }}
                className="w-[344px]"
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
            </div>
          </div>

          <nav aria-label="Workspace" className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto pt-3">
            {NAV.map((group, index) => (
              <div key={group.label ?? index} className="flex flex-col">
                {group.label && (
                  <p className="px-4 pb-1.5 text-[11px] font-medium text-faint">{group.label}</p>
                )}
                {group.items.map(link)}
              </div>
            ))}
            <div className="mt-auto flex flex-col pt-3">
              {FOOTER.map(link)}
              <button
                type="button"
                data-testid="sidecar-state"
                data-state={state}
                onClick={() => setDialog('engine')}
                style={{ '--strip-glow': state === 'ready' ? '#22c55e' : '#7ea8ff' } as CSSProperties}
                className="plane-strip mt-2 flex h-10 w-full items-center gap-2.5 border-t border-border px-4 text-[12px] text-muted hover:text-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
                title="The workspace engine: the ratchet process this window talks to"
              >
                <span className="flex size-3.5 items-center justify-center" aria-hidden>
                  <span className={cn('size-2 rounded-full', STATE_DOT[state])} />
                </span>
                <span className="truncate font-mono text-[11.5px]">Engine {state}</span>
              </button>
            </div>
          </nav>
        </aside>

        {/* Full-bleed right studio stage with frameless hairline top bar */}
        <div className="flex min-h-0 min-w-0 flex-col bg-surface">
          <header className="app-drag titlebar-right flex h-10 shrink-0 items-center justify-end gap-1 border-b border-border px-5">
            <div className="app-no-drag flex items-center gap-1">
              <button
                type="button"
                data-testid="profile"
                onClick={() => setDialog('profile')}
                title="The name your approvals and Room messages are recorded under"
                className={cn(
                  'inline-flex h-7 max-w-48 items-center gap-1.5 rounded-[4px] px-2.5 text-[12px] text-muted transition-[background-color,color] duration-140 hover:bg-foreground/[0.06] hover:text-foreground focus-visible:outline-2 focus-visible:outline-accent',
                  identity && 'font-mono text-foreground/90',
                )}
              >
                <CircleUserRound size={13} className="shrink-0 text-faint" aria-hidden />
                <span className="truncate">{identity ? `human:${identity}` : 'Set your name'}</span>
              </button>
              <span className="h-3.5 w-px bg-border" aria-hidden />
              <button
                type="button"
                data-testid="operations"
                onClick={() => setDialog('activity')}
                className={cn(
                  'inline-flex h-7 items-center gap-1.5 rounded-[4px] px-2.5 text-[12px] text-muted transition-[background-color,color] duration-140 hover:bg-foreground/[0.06] hover:text-foreground focus-visible:outline-2 focus-visible:outline-accent',
                  running > 0 && 'text-progress',
                )}
              >
                {running > 0 ? (
                  <LoaderCircle size={13} className="animate-spin" aria-hidden />
                ) : (
                  <Activity size={13} className="text-faint" aria-hidden />
                )}
                <span className="tabular-nums">{running > 0 ? `${running} running` : 'Activity'}</span>
              </button>
            </div>
          </header>

          <main className="min-h-0 flex-1 overflow-auto px-8 py-7">
            {ready ? <Outlet /> : <NotReady state={state} onDetails={() => setDialog('engine')} />}
          </main>
        </div>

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
    mutationFn: () => unwrap(ratchet().closeWorkspace({ workspace: current })),
    onSuccess: async () => {
      await queries.invalidateQueries({ queryKey: ['workspaces'] })
      await navigate({ to: '/' })
    },
  })
  return (
    <Menu
      label="Workspaces"
      className="w-76"
      trigger={{
        className:
          'inline-flex h-8 max-w-full items-center gap-2 rounded-[4px] px-1.5 text-[14px] text-foreground transition-colors duration-140 hover:bg-foreground/[0.08] focus-visible:outline-2 focus-visible:outline-accent',
        children: (
          <>
            <WorkspaceMonogram name={name ?? 'WS'} className="size-5.5 text-[9.5px]" />
            <span className="truncate font-semibold tracking-[-0.02em]">{name ?? 'Workspace'}</span>
            <ChevronsUpDown size={13} className="shrink-0 text-muted" aria-hidden />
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
                workspace.key === current ? <Check size={14} className="mt-0.5 shrink-0 text-accent" aria-hidden /> : null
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
    queryFn: () => unwrap<SidecarInfo>(ratchet().sidecarInfo({ workspace: ws })),
    enabled: open,
    refetchInterval: open ? 1_000 : false,
  })
  const restart = useMutation({ mutationFn: () => unwrap(ratchet().restartSidecar({ workspace: ws })) })
  const data = info.data
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Workspace engine"
      description="The ratchet process this window talks to. Each open workspace runs its own."
      className="w-[min(640px,92vw)]"
    >
      {data && (
        <dl className="grid grid-cols-5 gap-4 border-y border-border bg-well/70 px-4 py-3.5">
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
        <p className="text-[12px] font-medium text-foreground/90">Last output</p>
        <pre className="max-h-72 overflow-auto rounded-[5px] border border-border bg-well p-3.5 font-mono text-[12px] leading-relaxed text-muted">
          {data?.log.length ? data.log.join('\n') : 'No output yet.'}
        </pre>
      </div>
      <ErrorBox error={restart.error ?? info.error} />
      <div className="flex justify-end border-t border-border pt-4">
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
    mutationFn: () => unwrap<Settings>(ratchet().setSettings({ identity: name || null })),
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
        className="flex flex-col gap-5"
        onSubmit={(event) => {
          event.preventDefault()
          if (valid) save.mutate()
        }}
      >
        <div className="flex flex-col gap-1.5">
          <span
            className={cn(
              'flex h-8.5 items-center rounded-[5px] border border-border-strong bg-well transition-[background-color,border-color] duration-140 focus-within:border-accent focus-within:bg-surface focus-within:outline-2 focus-within:outline-accent/25 hover:border-faint/75',
              !valid && 'border-failed',
            )}
          >
            <span className="pl-3 font-mono text-[12px] text-faint">human:</span>
            <input
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder="your-name"
              aria-label="Your name"
              aria-invalid={!valid}
              name="profile-name"
              autoFocus
              className="h-full min-w-0 flex-1 bg-transparent pr-3 font-mono text-[12px] text-foreground outline-none placeholder:text-faint"
            />
          </span>
          <span className={cn('text-[12px]', valid ? 'text-muted' : 'text-failed')}>
            {valid
              ? 'One word. Leave it empty to type a name each time instead.'
              : 'One word: no spaces or colons.'}
          </span>
        </div>
        <ErrorBox error={save.error} />
        <div className="flex justify-end gap-2 border-t border-border pt-4">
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
        <ul className="divide-y divide-border border-y border-border">
          {listed.map((op) => (
            <li key={op.operation_id} className="flex min-h-11 items-center gap-3 py-2.5">
              <span className="font-medium text-foreground" title={op.kind}>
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
