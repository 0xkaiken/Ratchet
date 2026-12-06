import { useQuery, useQueryClient } from '@tanstack/react-query'
import { createFileRoute, useNavigate } from '@tanstack/react-router'
import { ChevronRight, FolderClosed, FolderOpen, FolderPlus } from 'lucide-react'
import { useEffect, useState } from 'react'

import type { Settings, SidecarState, WorkspaceInfo } from '../../../shared/ipc'
import { ErrorBox, List, Section, When, rowLink } from '@/components/common'
import { Button } from '@/components/ui/button'
import { ApiError, relay, unwrap } from '@/lib/relay'
import { cn } from '@/lib/utils'

export const Route = createFileRoute('/')({ component: WorkspacePicker })

const STATE_DOT: Record<SidecarState, string> = {
  starting: 'bg-progress',
  ready: 'bg-done',
  restarting: 'bg-attention',
  stopped: 'bg-faint',
  failed: 'bg-failed',
}

const folderName = (path: string): string => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path

/** No workspace open: recent workspaces, Open folder, Initialize folder. */
function WorkspacePicker() {
  const navigate = useNavigate()
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const settings = useQuery({ queryKey: ['settings'], queryFn: () => unwrap<Settings>(relay().getSettings()) })
  const open = useQuery({ queryKey: ['workspaces'], queryFn: () => unwrap<WorkspaceInfo[]>(relay().listWorkspaces()) })
  const queries = useQueryClient()
  // A workspace opened by the main process (startup) appears here.
  useEffect(
    () => relay().onSidecarState(() => void queries.invalidateQueries({ queryKey: ['workspaces'] })),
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
    <div className="flex h-full flex-col">
      <div className="titlebar app-drag h-10 shrink-0" />
      <main className="min-h-0 flex-1 overflow-auto rounded-t-lg border-t border-border bg-surface">
        <div className="mx-auto flex max-w-2xl flex-col gap-8 px-8 py-14">
          <header>
            <h1 className="text-[24px] leading-8 font-semibold tracking-tight">Open a workspace</h1>
            <p className="mt-1.5 max-w-[56ch] text-[14px] text-muted">
              A workspace is a project folder with a Relay ledger in it. Open one you already set up, or set up a
              new folder.
            </p>
            <div className="mt-5 flex gap-2">
              <Button variant="primary" disabled={busy} onClick={() => void enter(unwrap(relay().openWorkspace({})))}>
                <FolderOpen size={15} aria-hidden /> Open folder…
              </Button>
              <Button disabled={busy} onClick={() => void enter(unwrap(relay().initWorkspace({})))}>
                <FolderPlus size={15} aria-hidden /> Set up a new folder…
              </Button>
            </div>
          </header>
          {error && <ErrorBox error={{ message: error }} />}
          {(open.data?.length ?? 0) > 0 && (
            <Section title="Open now">
              <List>
                {open.data?.map((workspace) => (
                  <li key={workspace.key}>
                    <button
                      type="button"
                      data-testid="open-workspace"
                      className={cn(rowLink, 'w-full text-left')}
                      onClick={() => void navigate({ to: '/w/$ws', params: { ws: workspace.key } })}
                    >
                      <FolderClosed size={16} className="shrink-0 text-muted" aria-hidden />
                      <span className="min-w-0 flex-1">
                        <span className="block truncate font-medium">{workspace.name}</span>
                        <span className="block truncate font-mono text-[12px] text-muted">{workspace.path}</span>
                      </span>
                      <span className="flex items-center gap-1.5 text-[12px] text-muted">
                        <span className={cn('size-2 rounded-full', STATE_DOT[workspace.state])} aria-hidden />
                        {workspace.state}
                      </span>
                      <ChevronRight size={14} className="shrink-0 text-faint" aria-hidden />
                    </button>
                  </li>
                ))}
              </List>
            </Section>
          )}
          {recent.length > 0 && (
            <Section title="Recent">
              <List>
                {recent.map((entry) => (
                  <li key={entry.path}>
                    <button
                      type="button"
                      disabled={busy}
                      className={cn(rowLink, 'w-full text-left disabled:opacity-50')}
                      onClick={() => void enter(unwrap(relay().openWorkspace({ path: entry.path })))}
                    >
                      <FolderClosed size={16} className="shrink-0 text-faint" aria-hidden />
                      <span className="min-w-0 flex-1">
                        <span className="block truncate font-medium">{folderName(entry.path)}</span>
                        <span className="block truncate font-mono text-[12px] text-muted">{entry.path}</span>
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
