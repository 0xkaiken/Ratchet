import { useMutation, useQueryClient } from '@tanstack/react-query'
import { createFileRoute } from '@tanstack/react-router'
import { Check } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'

import { identity as identitySchema } from '../../../shared/ipc'
import { ErrorBox, PageHeader } from '@/components/common'
import { McpSettings } from '@/components/mcp-settings'
import { ModelSelect } from '@/components/model-select'
import { Button } from '@/components/ui/button'
import { Segmented } from '@/components/ui/segmented'
import { useAgents, useSettings, useStatus } from '@/lib/queries'
import { relay, unwrap } from '@/lib/relay'
import { cn } from '@/lib/utils'

export const Route = createFileRoute('/w/$ws/settings')({ component: SettingsScreen })

const THEMES = [
  { value: 'system', label: 'Match system' },
  { value: 'light', label: 'Light' },
  { value: 'dark', label: 'Dark' },
] as const

type Theme = (typeof THEMES)[number]['value']

function SettingsScreen() {
  const { ws } = Route.useParams()
  return <SettingsForm key={ws} ws={ws} />
}

function SettingsForm({ ws }: { ws: string }) {
  const settings = useSettings()
  const agents = useAgents(ws)
  const workspaceName = useStatus(ws).data?.workspace.name
  const queries = useQueryClient()
  const [identity, setIdentity] = useState('')
  const [theme, setTheme] = useState<Theme>('system')
  const [modelEdits, setModelEdits] = useState<Record<string, string>>({})
  const storedIdentity = settings.data?.identity ?? ''
  const storedTheme = settings.data?.theme ?? 'system'
  useEffect(() => {
    setIdentity(storedIdentity)
    setTheme(storedTheme)
  }, [storedIdentity, storedTheme])
  const valid = identity === '' || identitySchema.safeParse(identity).success
  const savedModels = settings.data?.roomModelDefaults[ws] ?? {}
  const modelValue = (agent: string) => (Object.hasOwn(savedModels, agent) ? savedModels[agent] ?? '' : '')
  const modelsDirty = Object.entries(modelEdits).some(([agent, value]) => value.trim() !== modelValue(agent))
  const dirty = settings.data && ((settings.data.identity ?? '') !== identity || settings.data.theme !== theme || modelsDirty)
  const save = useMutation({
    mutationFn: () => {
      const models = Object.fromEntries(
        Object.entries({ ...savedModels, ...modelEdits }).flatMap(([agent, value]) =>
          value.trim() ? [[agent, value.trim()]] : [],
        ),
      )
      return unwrap(relay().setSettings({
        identity: identity || null,
        theme,
        ...(modelsDirty ? { roomModels: { workspace: ws, models } } : {}),
      }))
    },
    onSuccess: (saved) => {
      queries.setQueryData(['settings'], saved)
      setModelEdits({})
      const dark = theme === 'dark' || (theme === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches)
      document.documentElement.classList.toggle('dark', dark)
    },
  })
  return (
    <div className="flex max-w-2xl flex-col gap-6">
      <PageHeader title="Settings" />
      <form
        className="flex flex-col"
        onSubmit={(event) => {
          event.preventDefault()
          save.mutate()
        }}
      >
        <Group title="This app" body="On this computer, in every workspace." />
        <Row
          title="Your name"
          body="Fills in the “Recorded as” field when you approve, freeze a plan or ask in a Room. You still see it before anything is recorded. Leave it empty to type it every time."
        >
          <span
            className={cn(
              'flex h-8 w-56 items-center rounded-md border border-border-strong bg-surface transition-colors focus-within:border-accent focus-within:outline-2 focus-within:outline-accent/30 hover:border-faint',
              !valid && 'border-failed',
            )}
          >
            <span className="pl-2.5 font-mono text-[12px] text-muted">human:</span>
            <input
              value={identity}
              onChange={(e) => setIdentity(e.target.value)}
              placeholder="not set"
              aria-label="Your name"
              aria-invalid={!valid}
              className="h-full min-w-0 flex-1 bg-transparent pr-2.5 font-mono text-[12px] outline-none placeholder:text-faint"
            />
          </span>
          {!valid && <p className="mt-1.5 text-[12px] text-failed">One word: no spaces or colons.</p>}
        </Row>
        <Row title="Appearance" body="Light, dark, or whatever your system is set to.">
          <Segmented label="Theme" value={theme} onChange={setTheme} options={THEMES} />
        </Row>
        <Group
          title="This workspace"
          body={`Saved for ${workspaceName ?? 'this workspace'} only. Other workspaces keep their own.`}
        />
        <section className="flex flex-col gap-3 border-b border-border py-5" aria-labelledby="room-model-defaults">
          <div>
            <h3 className="font-medium" id="room-model-defaults">Default Room models</h3>
            <p className="mt-0.5 text-muted">
              Used for Room messages in this workspace when the seat has no model.
            </p>
          </div>
          <ErrorBox error={agents.error} />
          {agents.data?.length === 0 && <p className="text-muted">Add an agent to the workspace to set its default model.</p>}
          {agents.data?.map((agent) => (
            <label key={agent.name} className="grid grid-cols-[minmax(0,1fr)_14rem] items-center gap-3">
              <span className="truncate">{agent.name}</span>
              <ModelSelect
                workspace={ws}
                agent={agent.name}
                label={`Default model for ${agent.name}`}
                fallback={agent.configured_model}
                configured={agent.configured_model}
                disabled={!settings.data || save.isPending}
                value={Object.hasOwn(modelEdits, agent.name) ? modelEdits[agent.name] ?? '' : modelValue(agent.name)}
                onChange={(value) => setModelEdits({ ...modelEdits, [agent.name]: value })}
              />
            </label>
          ))}
        </section>
        <div className="flex items-center gap-3 pt-5">
          <Button type="submit" variant="primary" disabled={!valid || !dirty || save.isPending}>
            Save changes
          </Button>
          {save.isSuccess && !dirty && (
            <span className="flex items-center gap-1.5 text-[12px] text-done">
              <Check size={13} aria-hidden /> Saved
            </span>
          )}
        </div>
      </form>
      <ErrorBox error={save.error} />
      <McpSettings workspace={ws} />
    </div>
  )
}

/** A heading over the settings that share a scope. */
function Group({ title, body }: { title: string; body: string }) {
  return (
    <div className="mt-7 border-b border-border pb-2.5 first:mt-0">
      <h2 className="text-[15px] font-semibold tracking-tight">{title}</h2>
      <p className="text-muted">{body}</p>
    </div>
  )
}

/** A setting: what it is on the left, its control on the right. */
function Row({ title, body, children }: { title: string; body: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[minmax(0,1fr)_auto] items-start gap-8 border-b border-border py-5">
      <div>
        <p className="font-medium">{title}</p>
        <p className="mt-0.5 max-w-[52ch] text-muted">{body}</p>
      </div>
      <div>{children}</div>
    </div>
  )
}
