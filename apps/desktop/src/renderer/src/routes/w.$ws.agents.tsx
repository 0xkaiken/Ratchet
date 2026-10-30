import { createFileRoute } from '@tanstack/react-router'

import { Empty, ErrorBox, Loading, PageHeader, StateBadge } from '@/components/common'
import { useAgents } from '@/lib/queries'

export const Route = createFileRoute('/w/$ws/agents')({ component: Agents })

/** The configured agents and their auth statements; never a secret. */
function Agents() {
  const { ws } = Route.useParams()
  const agents = useAgents(ws)
  if (agents.isPending) return <Loading />
  if (agents.isError) return <ErrorBox error={agents.error} />
  return (
    <div className="flex max-w-5xl flex-col gap-4">
      <PageHeader
        title="Agents"
        meta="From relay.yaml. Keys stay in the environment; the app only says whether one is configured."
      />
      {agents.data.length === 0 ? (
        <Empty>No agents configured.</Empty>
      ) : (
        <table className="w-full border-collapse rounded-md border border-border bg-surface">
          <thead className="text-left text-muted">
            <tr className="border-b border-border">
              {['name', 'backend', 'adapter', 'model', 'auth'].map((h) => (
                <th key={h} className="px-3 py-1.5 font-medium">
                  {h}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {agents.data.map((agent) => (
              <tr key={agent.name} className="h-9 border-b border-border last:border-0">
                <td className="px-3 font-medium">{agent.name}</td>
                <td className="px-3 font-mono">{agent.backend}</td>
                <td className="px-3 font-mono">{agent.adapter}</td>
                <td className="px-3 font-mono text-muted">{agent.model_display}</td>
                <td className="px-3">
                  <StateBadge
                    state={agent.auth}
                    tone={agent.auth === 'not configured' ? 'attention' : agent.auth === 'configured' ? 'done' : 'neutral'}
                  />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  )
}
