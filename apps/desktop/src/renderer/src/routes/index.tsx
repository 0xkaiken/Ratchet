import { useQuery, useQueryClient } from '@tanstack/react-query'
import { createFileRoute, useNavigate } from '@tanstack/react-router'
import { FolderOpen, FolderPlus } from 'lucide-react'
import { useEffect, useState } from 'react'

import type { Settings, WorkspaceInfo } from '../../../shared/ipc'
import { Button } from '@/components/ui/button'
import { ApiError, relay, unwrap } from '@/lib/relay'

export const Route = createFileRoute('/')({ component: WorkspacePicker })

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
      await navigate({ to: '/w/$ws', params: { ws: workspace.key } })
    } catch (err) {
      if (!(err instanceof ApiError && err.code === 'cancelled')) setError((err as Error).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <main className="mx-auto flex h-full max-w-xl flex-col justify-center gap-6 px-6">
      <header>
        <h1 className="text-xl font-semibold">Relay</h1>
        <p className="text-muted">Open a workspace initialized with `relay init`, or initialize a folder.</p>
      </header>
      <div className="flex gap-2">
        <Button variant="primary" disabled={busy} onClick={() => void enter(unwrap(relay().openWorkspace({})))}>
          <FolderOpen size={14} /> Open folder…
        </Button>
        <Button disabled={busy} onClick={() => void enter(unwrap(relay().initWorkspace({})))}>
          <FolderPlus size={14} /> Initialize folder…
        </Button>
      </div>
      {error && (
        <p role="alert" className="rounded-md border border-failed p-3 font-mono text-failed">
          {error}
        </p>
      )}
      {(open.data?.length ?? 0) > 0 && (
        <section>
          <h2 className="mb-2 font-medium text-muted">Open</h2>
          <ul className="divide-y divide-border rounded-md border border-border bg-surface">
            {open.data?.map((workspace) => (
              <li key={workspace.key}>
                <button
                  type="button"
                  data-testid="open-workspace"
                  className="w-full px-3 py-2 text-left hover:bg-background"
                  onClick={() => void navigate({ to: '/w/$ws', params: { ws: workspace.key } })}
                >
                  {workspace.name} <span className="font-mono text-muted">{workspace.path}</span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
      {(settings.data?.recent.length ?? 0) > 0 && (
        <section>
          <h2 className="mb-2 font-medium text-muted">Recent</h2>
          <ul className="divide-y divide-border rounded-md border border-border bg-surface">
            {settings.data?.recent.map((entry) => (
              <li key={entry.path}>
                <button
                  type="button"
                  disabled={busy}
                  className="w-full px-3 py-2 text-left font-mono hover:bg-background"
                  onClick={() => void enter(unwrap(relay().openWorkspace({ path: entry.path })))}
                >
                  {entry.path}
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </main>
  )
}
