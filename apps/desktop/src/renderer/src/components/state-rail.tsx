// The task state rail (design §4): the nine states in order as one
// segmented track. Visited segments are filled, the current one carries
// the state's tone, and every segment is named.

import { RAIL_LABEL, stateLabel } from '@/lib/labels'
import { TASK_STATES, type Transition } from '@/lib/types'
import { cn } from '@/lib/utils'

const currentTone = (name: string) =>
  name === 'done' ? 'bg-done' : name === 'approval_required' ? 'bg-attention' : 'bg-progress'

export function StateRail({ state, transitions = [] }: { state: string; transitions?: Transition[] }) {
  const current = TASK_STATES.indexOf(state as (typeof TASK_STATES)[number])
  const at = new Map(transitions.map((t) => [t.to, t.at]))
  return (
    <ol className="grid grid-cols-9 gap-1" aria-label="Task state">
      {TASK_STATES.map((name, index) => {
        const visited = index < current
        const isCurrent = index === current
        const reached = at.get(name)
        return (
          <li
            key={name}
            aria-current={isCurrent ? 'step' : undefined}
            title={`${stateLabel(name)} (${name})${reached ? `, reached ${new Date(reached).toLocaleString()}` : ''}`}
            className="flex min-w-0 flex-col gap-1.5"
          >
            <span
              className={cn(
                'h-1 rounded-full',
                visited && 'bg-done/55',
                isCurrent && currentTone(name),
                !visited && !isCurrent && 'bg-border',
              )}
              aria-hidden
            />
            <span
              className={cn(
                'truncate text-[11.5px]',
                isCurrent ? 'font-semibold text-foreground' : visited ? 'text-muted' : 'text-faint',
              )}
            >
              {RAIL_LABEL[name]}
            </span>
          </li>
        )
      })}
    </ol>
  )
}
