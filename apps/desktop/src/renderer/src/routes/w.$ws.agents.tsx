import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { createFileRoute } from '@tanstack/react-router'
import { Bot, ChevronRight, Plus, RefreshCw, Trash2 } from 'lucide-react'
import { type CSSProperties, useState } from 'react'

import type { AgentSetup } from '../../../shared/ipc'
import { Empty, ErrorBox, List, Loading, PageHeader, RoleOrb, Section, StateBadge, roleGlowColor } from '@/components/common'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Field, Input, Select } from '@/components/ui/field'
import { Segmented } from '@/components/ui/segmented'
import { Table, Td, Th } from '@/components/ui/table'
import { humanize } from '@/lib/labels'
import { useAgents } from '@/lib/queries'
import { DEBATE_ROLES } from '@/lib/roles'
import { ratchet, unwrap } from '@/lib/ratchet'

export const Route = createFileRoute('/w/$ws/agents')({ component: Agents })

const BACKEND: Record<string, string> = {
  api: 'Model API',
  runner: 'Coding agent',
  harness: 'Coding agent',
}

/** The roles most workspaces bind, and what each one is for. */
const MAIN_ROLES = [
  { role: 'planner', body: 'Plans the work and answers decisions in Rooms.' },
  { role: 'implementer', body: 'Makes the change. Needs an agent that can edit files.' },
  { role: 'reviewer', body: 'Reads the change before it reaches you.' },
] as const

const OTHER_ROLES = ['adversarial_reviewer', 'researcher', 'domain_expert', 'participant']

type Runner = AgentSetup['runners'][number]

const setupKey = (ws: string) => ['agent-setup', ws]

/** After any edit: the screen's own view and everything read from the engine. */
function useSetupEdit<T>(ws: string, edit: (input: T) => Promise<AgentSetup>) {
  const queries = useQueryClient()
  return useMutation({
    mutationFn: edit,
    onSuccess: (setup) => {
      queries.setQueryData(setupKey(ws), setup)
      void queries.invalidateQueries({ queryKey: [ws] })
    },
  })
}

/** The workspace's agents, what is installed on this computer, and who holds which role. */
function Agents() {
  const { ws } = Route.useParams()
  const agents = useAgents(ws)
  const setup = useQuery({
    queryKey: setupKey(ws),
    queryFn: () => unwrap<AgentSetup>(ratchet().agentSetup({ workspace: ws })),
  })
  const [adding, setAdding] = useState<Runner | null>(null)
  const remove = useSetupEdit(ws, (name: string) => unwrap<AgentSetup>(ratchet().removeAgent({ workspace: ws, name })))
  if (agents.isPending) return <Loading />
  if (agents.isError) return <ErrorBox error={agents.error} />
  const rolesOf = (name: string) =>
    Object.entries(setup.data?.roles ?? {}).flatMap(([role, agent]) => (agent === name ? [role] : []))
  return (
    <div className="flex max-w-5xl flex-col gap-8">
      <PageHeader
        title="Agents"
        meta="The agents this workspace can call. They are saved in ratchet.yaml. Keys stay in your environment and are never shown here."
      />

      <Section title="In this workspace" count={agents.data.length}>
        {agents.data.length === 0 ? (
          <Empty icon={Bot} title="No agents yet">
            Add one of the coding agents below to start building in this workspace.
          </Empty>
        ) : (
          <Table>
            <thead>
              <tr>
                <Th>Name</Th>
                <Th>Kind</Th>
                <Th>Adapter</Th>
                <Th>Model</Th>
                <Th>Roles</Th>
                <Th>Sign-in</Th>
                <Th className="w-10" />
              </tr>
            </thead>
            <tbody>
              {agents.data.map((agent) => {
                const roles = rolesOf(agent.name)
                return (
                  <tr key={agent.name} className="border-t border-border transition-colors duration-140 hover:bg-subtle/60">
                    <Td className="font-medium">
                      <span className="inline-flex items-center gap-2.5">
                        <RoleOrb name={agent.name} size="sm" />
                        <span>{agent.name}</span>
                      </span>
                    </Td>
                    <Td title={agent.backend} className="text-muted">
                      {BACKEND[agent.backend] ?? humanize(agent.backend)}
                    </Td>
                    <Td className="font-mono text-[12px] text-muted">{agent.adapter}</Td>
                    <Td className="font-mono text-[12px] text-muted">{agent.model_display}</Td>
                    <Td className="text-muted">
                      {roles.length > 0 ? roles.map(humanize).join(', ') : <span className="text-faint">None</span>}
                    </Td>
                    <Td>
                      <StateBadge
                        state={agent.auth}
                        tone={
                          agent.auth === 'not configured' ? 'attention' : agent.auth === 'configured' ? 'done' : 'neutral'
                        }
                      />
                    </Td>
                    <Td className="text-right">
                      <Button
                        variant="ghost"
                        size="icon"
                        aria-label={`Remove ${agent.name}`}
                        title={
                          roles.length > 0 ? 'Give its roles to another agent first' : `Remove ${agent.name} from this workspace`
                        }
                        disabled={roles.length > 0 || remove.isPending}
                        onClick={() => remove.mutate(agent.name)}
                      >
                        <Trash2 size={14} aria-hidden />
                      </Button>
                    </Td>
                  </tr>
                )
              })}
            </tbody>
          </Table>
        )}
        <ErrorBox error={remove.error} />
      </Section>

      <Section
        title="On this computer"
        actions={
          <Button variant="ghost" size="sm" disabled={setup.isFetching} onClick={() => void setup.refetch()}>
            <RefreshCw size={13} aria-hidden /> Check again
          </Button>
        }
      >
        <ErrorBox error={setup.error} />
        {setup.data && (
          <ul className="divide-y divide-border border-y border-border">
            {setup.data.runners.map((runner) => (
              <li
                key={runner.adapter}
                style={{ '--strip-glow': roleGlowColor(runner.command) } as CSSProperties}
                className="plane-strip flex min-h-16 items-center gap-4 px-4 py-3.5"
              >
                <RoleOrb name={runner.command} size="lg" />
                <div className="min-w-0 flex-1">
                  <p className="font-medium text-foreground">{runner.label}</p>
                  <p className="mt-0.5 text-pretty text-[12px] text-muted">
                    {runner.installed ? (
                      <>
                        Found as <span className="font-mono text-foreground/85">{runner.command}</span>. It signs in with its own
                        account.
                      </>
                    ) : (
                      <>
                        <span className="font-mono">{runner.command}</span> is not on your PATH. Install it and sign
                        in with it, then check again.
                      </>
                    )}
                  </p>
                </div>
                {runner.configuredAs.length > 0 && (
                  <span className="rounded-[4px] border border-border bg-well px-2 py-0.5 font-mono text-[11.5px] text-muted">
                    In this workspace as {runner.configuredAs.join(', ')}
                  </span>
                )}
                {runner.installed ? (
                  <Button size="sm" onClick={() => setAdding(runner)}>
                    <Plus size={14} aria-hidden /> Add {runner.label}
                  </Button>
                ) : (
                  <StateBadge state="not found" tone="neutral" />
                )}
              </li>
            ))}
          </ul>
        )}
      </Section>

      {setup.data && agents.data.length > 0 && (
        <Roles ws={ws} setup={setup.data} names={agents.data.map((agent) => agent.name)} />
      )}

      {adding && setup.data && (
        <AddAgentDialog ws={ws} runner={adding} taken={setup.data.agents.map((a) => a.name)} onClose={() => setAdding(null)} />
      )}
    </div>
  )
}

/** Who answers in each role. New Rooms take their seats from here. */
function Roles({ ws, setup, names }: { ws: string; setup: AgentSetup; names: string[] }) {
  const bind = useSetupEdit(ws, (input: { role: string; agent: string | null }) =>
    unwrap<AgentSetup>(ratchet().setRole({ workspace: ws, role: input.role as never, agent: input.agent })),
  )
  const row = (role: string, body?: string) => (
    <li key={role} className="flex min-h-14 items-center gap-3.5 px-2 py-2.5">
      <RoleOrb name={role} size="sm" />
      <div className="min-w-0 flex-1">
        <p className="font-medium text-foreground" title={role}>
          {humanize(role)}
        </p>
        {body && <p className="text-[12px] text-muted">{body}</p>}
      </div>
      <Select
        aria-label={`Agent for ${humanize(role)}`}
        className="w-52"
        value={setup.roles[role] ?? ''}
        disabled={bind.isPending}
        onChange={(event) => bind.mutate({ role, agent: event.target.value || null })}
      >
        <option value="">Nobody</option>
        {names.map((name) => (
          <option key={name} value={name}>
            {name}
          </option>
        ))}
      </Select>
    </li>
  )
  const debateEmpty = DEBATE_ROLES.filter((role) => !setup.roles[role])
  return (
    <Section title="Roles">
      <p className="-mt-1 text-pretty text-muted">Which agent answers in each role. New Rooms take their seats from here.</p>
      <List>{MAIN_ROLES.map(({ role, body }) => row(role, body))}</List>
      <div className="mt-3">
        <h3 className="font-medium text-foreground">For discussions</h3>
        <p className="mt-0.5 text-pretty text-[12.5px] text-muted">
          {debateEmpty.length === 0
            ? 'The built-in debate calls these four roles. All of them have an agent.'
            : 'The built-in debate calls these four roles. A discussion starts once each has an agent; one agent can hold several.'}
        </p>
      </div>
      <List>{DEBATE_ROLES.map((role) => row(role, role === 'moderator' ? 'Writes the summary at the end.' : undefined))}</List>
      <details className="group mt-1" open={OTHER_ROLES.some((role) => setup.roles[role])}>
        <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 rounded-sm text-[12px] font-medium text-muted transition-colors duration-140 hover:text-foreground focus-visible:outline-2 focus-visible:outline-accent">
          <ChevronRight size={13} className="transition-transform duration-150 group-open:rotate-90" aria-hidden />
          More roles
        </summary>
        <List className="mt-2.5">{OTHER_ROLES.map((role) => row(role))}</List>
      </details>
      <ErrorBox error={bind.error} />
    </Section>
  )
}

const ACCESS = [
  { value: 'workspace_write', label: 'Can edit files' },
  { value: 'read_only', label: 'Read only' },
] as const

/** The first free name: `claude`, then `claude-2`, `claude-3`. */
function freeName(base: string, taken: string[]): string {
  if (!taken.includes(base)) return base
  let index = 2
  while (taken.includes(`${base}-${index}`)) index += 1
  return `${base}-${index}`
}

function AddAgentDialog({
  ws,
  runner,
  taken,
  onClose,
}: {
  ws: string
  runner: Runner
  taken: string[]
  onClose: () => void
}) {
  const [name, setName] = useState(() => freeName(runner.command, taken))
  const [grant, setGrant] = useState<(typeof ACCESS)[number]['value']>('workspace_write')
  const add = useSetupEdit(ws, () =>
    unwrap<AgentSetup>(
      ratchet().addAgent({
        workspace: ws,
        name: name.trim(),
        adapter: runner.adapter,
        ...(runner.canEdit ? { grant } : {}),
      }),
    ),
  )
  const valid = /^[a-zA-Z][a-zA-Z0-9_-]{0,63}$/.test(name.trim())
  const duplicate = taken.includes(name.trim())
  return (
    <Dialog
      open
      onClose={onClose}
      title={`Add ${runner.label}`}
      description="Adds it to this workspace's ratchet.yaml. It keeps using its own sign-in; Ratchet stores no key."
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault()
          add.mutate(undefined, { onSuccess: onClose })
        }}
      >
        <Field
          label="Name"
          hint="What this agent is called in this workspace."
          error={
            duplicate
              ? 'An agent with this name is already in this workspace.'
              : !valid && name
                ? 'Letters, digits, - and _, starting with a letter.'
                : undefined
          }
        >
          <Input value={name} onChange={(event) => setName(event.target.value)} name="agent-name" aria-invalid={!valid || duplicate} />
        </Field>
        {runner.canEdit ? (
          <div className="flex flex-col gap-1.5">
            <span className="text-[12px] font-medium text-foreground/90">Access</span>
            <Segmented label="Access" value={grant} onChange={setGrant} options={ACCESS} />
            <span className="text-[12px] text-muted">
              {grant === 'workspace_write'
                ? 'It can change files in this workspace. Builds need this.'
                : 'It can read the workspace and answer, and cannot change files.'}
            </span>
          </div>
        ) : (
          <p className="border-l-2 border-border-strong bg-well/60 px-3.5 py-2.5 text-pretty text-muted">
            {runner.label} can read the workspace and answer. It cannot be given write access yet, so it cannot run
            builds.
          </p>
        )}
        <ErrorBox error={add.error} />
        <div className="flex justify-end gap-2 border-t border-border pt-4">
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={!valid || duplicate || add.isPending}>
            Add agent
          </Button>
        </div>
      </form>
    </Dialog>
  )
}
