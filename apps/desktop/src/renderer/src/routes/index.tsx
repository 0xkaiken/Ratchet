import { useQuery, useQueryClient } from '@tanstack/react-query'
import { createFileRoute, useNavigate } from '@tanstack/react-router'
import { ArrowRight, FolderOpen, FolderPlus } from 'lucide-react'
import { type CSSProperties, useEffect, useState } from 'react'

import type { Settings, SidecarState, WorkspaceInfo } from '../../../shared/ipc'
import { ErrorBox, List, Section, When, WorkspaceMonogram, rowLink } from '@/components/common'
import { Button } from '@/components/ui/button'
import { ApiError, ratchet, unwrap } from '@/lib/ratchet'
import { cn } from '@/lib/utils'

export const Route = createFileRoute('/')({ component: WorkspacePicker })

const STATE_DOT: Record<SidecarState, string> = {
  starting: 'bg-progress',
  ready: 'bg-done shadow-[0_0_8px_color-mix(in_srgb,var(--state-done)_80%,transparent)]',
  restarting: 'bg-attention',
  stopped: 'bg-faint',
  failed: 'bg-failed',
}

const folderName = (path: string): string => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path

/** No workspace open: full-bleed twilight horizon + architectural workspace directory. */
function WorkspacePicker() {
  const navigate = useNavigate()
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const settings = useQuery({ queryKey: ['settings'], queryFn: () => unwrap<Settings>(ratchet().getSettings()) })
  const open = useQuery({ queryKey: ['workspaces'], queryFn: () => unwrap<WorkspaceInfo[]>(ratchet().listWorkspaces()) })
  const queries = useQueryClient()
  // A workspace opened by the main process (startup) appears here.
  useEffect(
    () => ratchet().onSidecarState(() => void queries.invalidateQueries({ queryKey: ['workspaces'] })),
    [queries],
  )

  const enter = async (call: Promise<WorkspaceInfo>): Promise<void> => {
    setBusy(true)
    setError(null)
    try {
      const workspace = await call
      await queries.invalidateQueries({ queryKey: ['workspaces'] })
      await navigate({ to: '/w/$ws', params: { ws: workspace.key } })
    } catch (err) {
      if (!(err instanceof ApiError && err.code === 'cancelled')) setError((err as Error).message)
    } finally {
      setBusy(false)
    }
  }

  const openPaths = new Set(open.data?.map((workspace) => workspace.path))
  const recent = settings.data?.recent.filter((entry) => !openPaths.has(entry.path)) ?? []

  return (
    <div className="picker-nebula relative flex h-dvh flex-col overflow-hidden">
      <div aria-hidden className="starfield pointer-events-none absolute inset-x-0 top-0 h-60" />
      <header className="app-drag titlebar-right relative z-10 flex h-11 shrink-0 items-center border-b border-border/60 px-6">
        <span className="flex items-center gap-2 text-[13px] font-semibold tracking-[-0.02em] text-foreground">
          <svg width="15" height="15" viewBox="0 0 16 16" fill="none" aria-hidden className="text-foreground">
            <rect x="1.5" y="1.5" width="5" height="5" rx="1" stroke="currentColor" strokeWidth="1.4" />
            <rect x="9.5" y="9.5" width="5" height="5" rx="1" fill="currentColor" />
            <path d="M6.5 4H10.5C11.3284 4 12 4.67157 12 5.5V9.5" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
          </svg>
          Ratchet
        </span>
      </header>

      <main className="relative z-10 min-h-0 flex-1 overflow-auto">
        <div className="mx-auto flex min-h-full max-w-3xl flex-col justify-center gap-10 px-10 py-14">
          <header className="flex flex-col items-start">
            <h1 className="text-balance text-[34px] leading-10 font-medium tracking-[-0.035em] text-foreground">
              Open a workspace
            </h1>
            <p className="mt-2.5 max-w-[52ch] text-pretty text-[14px] leading-relaxed text-muted">
              A workspace is a project folder with a Ratchet ledger in it. Open one you already set up, or set up a
              new folder.
            </p>
            <div className="mt-6 flex flex-wrap gap-2.5">
              <Button variant="primary" disabled={busy} onClick={() => void enter(unwrap(ratchet().openWorkspace({})))}>
                <FolderOpen size={15} aria-hidden /> Open folder…
              </Button>
              <Button disabled={busy} onClick={() => void enter(unwrap(ratchet().initWorkspace({})))}>
                <FolderPlus size={15} aria-hidden /> Set up a new folder…
              </Button>
            </div>
          </header>

          {error && <ErrorBox error={{ message: error }} />}

          {(open.data?.length ?? 0) > 0 && (
            <Section title="Open now" count={open.data?.length}>
              <ul className="divide-y divide-border border-y border-border">
                {open.data?.map((workspace) => (
                  <li key={workspace.key}>
                    <button
                      type="button"
                      data-testid="open-workspace"
                      style={{ '--strip-glow': workspace.state === 'ready' ? '#22c55e' : '#3b82f6' } as CSSProperties}
                      className="plane-strip group flex w-full items-center gap-4 px-4 py-3.5 text-left focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
                      onClick={() => void navigate({ to: '/w/$ws', params: { ws: workspace.key } })}
                    >
                      <WorkspaceMonogram name={workspace.name} className="size-7.5 text-[10.5px]" />
                      <span className="min-w-0 flex-1">
                        <span className="block truncate font-medium text-foreground">{workspace.name}</span>
                        <span className="block truncate font-mono text-[12px] text-faint">{workspace.path}</span>
                      </span>
                      <span className="flex items-center gap-1.5 font-mono text-[11.5px] text-muted">
                        <span className={cn('size-1.5 rounded-full', STATE_DOT[workspace.state])} aria-hidden />
                        {workspace.state}
                      </span>
                      <ArrowRight
                        size={14}
                        className="shrink-0 text-faint transition-[color,transform] duration-140 group-hover:translate-x-0.5 group-hover:text-foreground"
                        aria-hidden
                      />
                    </button>
                  </li>
                ))}
              </ul>
            </Section>
          )}

          {recent.length > 0 && (
            <Section title="Recent" count={recent.length}>
              <List>
                {recent.map((entry) => (
                  <li key={entry.path}>
                    <button
                      type="button"
                      disabled={busy}
                      className={cn(rowLink, 'group w-full py-2.5 text-left disabled:opacity-50')}
                      onClick={() => void enter(unwrap(ratchet().openWorkspace({ path: entry.path })))}
                    >
                      <WorkspaceMonogram name={folderName(entry.path)} className="size-7 text-[10.5px]" />
                      <span className="min-w-0 flex-1">
                        <span className="block truncate font-medium text-foreground">{folderName(entry.path)}</span>
                        <span className="block truncate font-mono text-[12px] text-faint">{entry.path}</span>
                      </span>
                      <When at={entry.openedAt} />
                    </button>
                  </li>
                ))}
              </List>
            </Section>
          )}
        </div>
      </main>
    </div>
  )
}
