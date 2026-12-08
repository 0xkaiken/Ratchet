import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import type { McpServerOption } from '../../../shared/api/McpServerOption'
import { ErrorBox } from '@/components/common'
import { Button } from '@/components/ui/button'
import { Field, Select } from '@/components/ui/field'
import { useAgents, useSettings } from '@/lib/queries'
import { ratchet, unwrap } from '@/lib/ratchet'

const MCP_ADAPTERS = ['codex_cli', 'codex', 'claude_code']

export function McpSettings({ workspace }: { workspace: string }) {
  const agents = useAgents(workspace)
  const [agent, setAgent] = useState('')
  const eligible =
    agents.data?.filter(
      (item) => (item.backend === 'runner' || item.backend === 'harness') && MCP_ADAPTERS.includes(item.adapter),
    ) ?? []
  const selected = eligible.find((item) => item.name === agent)?.name ?? eligible[0]?.name
  return (
    <section
      aria-labelledby="mcp-servers"
      className="flex flex-col gap-4 border-t border-border pt-6"
    >
      <div>
        <h3 id="mcp-servers" className="text-[14px] font-semibold tracking-[-0.015em] text-foreground">
          MCP Servers
        </h3>
        <p className="mt-1 max-w-[60ch] text-pretty text-[12.5px] text-muted">
          Pick from the servers registered in each agent's own CLI. An agent loads them when it runs a build, or
          answers an Ask, with access to edit files. Rooms and discussions are read-only and load none.
        </p>
      </div>
      <ErrorBox error={agents.error} />
      {selected ? (
        <>
          <div className="max-w-xs">
            <Field label="MCP agent">
              <Select value={selected} onChange={(event) => setAgent(event.target.value)} aria-label="MCP agent">
                {eligible.map((item) => <option key={item.name} value={item.name}>{item.name}</option>)}
              </Select>
            </Field>
          </div>
          <AgentServers key={selected} workspace={workspace} agent={selected} />
        </>
      ) : agents.isSuccess && <p className="text-muted">Add a Codex or Claude Code agent to choose MCP servers.</p>}
    </section>
  )
}

function AgentServers({ workspace, agent }: { workspace: string; agent: string }) {
  const settings = useSettings()
  const queries = useQueryClient()
  const [draft, setDraft] = useState<string[] | null>(null)
  const registry = useQuery({
    queryKey: ['mcp-servers', workspace, agent],
    queryFn: () => unwrap<McpServerOption[]>(ratchet().agentMcpServers({ workspace, agent })),
    staleTime: 30_000,
    retry: false,
  })
  const saved = settings.data?.mcpServers[workspace]?.[agent]
  const checked = draft ?? saved ?? []
  const dirty = !saved || checked.length !== saved.length || checked.some((name) => !saved.includes(name))
  const save = useMutation({
    mutationFn: () => unwrap(ratchet().setSettings({ mcpSelection: { workspace, agent, servers: checked } })),
    onSuccess: (value) => {
      queries.setQueryData(['settings'], value)
      setDraft(null)
    },
  })
  const options = registry.data ?? []
  const missing = checked.filter((name) => !options.some((server) => server.name === name))
  return (
    <>
      <ErrorBox error={registry.error ?? save.error} />
      {registry.isPending && <p role="status" className="text-muted">Loading registered servers…</p>}
      {registry.isSuccess && (
        <>
          {options.length === 0 && missing.length === 0 && (
            <p className="text-muted">This agent has no registered MCP servers.</p>
          )}
          <div className="divide-y divide-border border-y border-border">
            {[...options, ...missing.map((name) => ({ name, enabled: false }))].map((server) => (
              <label
                key={server.name}
                className="flex cursor-pointer items-center gap-3 px-2 py-2.5 transition-colors duration-140 hover:bg-foreground/[0.04]"
              >
                <input
                  type="checkbox"
                  className="accent-accent"
                  checked={checked.includes(server.name)}
                  disabled={save.isPending || (!server.enabled && !checked.includes(server.name))}
                  onChange={(event) => setDraft(event.target.checked
                    ? [...checked, server.name]
                    : checked.filter((name) => name !== server.name))}
                />
                <span className="font-mono text-[12.5px] text-foreground">{server.name}</span>
                {!server.enabled && (
                  <span className="ml-auto rounded-[4px] border border-border bg-well px-2 py-0.5 text-[11px] text-faint">
                    Unavailable
                  </span>
                )}
              </label>
            ))}
          </div>
          <div className="flex items-center gap-3 pt-1">
            <Button type="button" variant="primary" disabled={!settings.data || !dirty || save.isPending} onClick={() => save.mutate()}>
              Save MCP servers
            </Button>
            {save.isSuccess && !dirty && <span role="status" className="text-[12px] text-done">Saved</span>}
          </div>
        </>
      )}
    </>
  )
}
