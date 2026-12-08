// The task state rail (design §4): the nine states in order as one
// segmented track. Visited segments are filled, the current one carries
// the state's tone, and every segment is named.

import { RAIL_LABEL, stateLabel } from '@/lib/labels'
import { TASK_STATES, type Transition } from '@/lib/types'
import { cn } from '@/lib/utils'

const currentTone = (name: string) =>
  name === 'done'
    ? 'bg-done shadow-[0_0_8px_color-mix(in_srgb,var(--state-done)_45%,transparent)]'
    : name === 'approval_required'
      ? 'bg-attention shadow-[0_0_8px_color-mix(in_srgb,var(--state-attention)_45%,transparent)]'
      : 'bg-progress shadow-[0_0_8px_color-mix(in_srgb,var(--state-progress)_45%,transparent)]'

export function StateRail({ state, transitions = [] }: { state: string; transitions?: Transition[] }) {
  const current = TASK_STATES.indexOf(state as (typeof TASK_STATES)[number])
  const at = new Map(transitions.map((t) => [t.to, t.at]))
  return (
    <ol className="grid grid-cols-9 gap-1.5" aria-label="Task state">
      {TASK_STATES.map((name, index) => {
        const visited = index < current
        const isCurrent = index === current
        const reached = at.get(name)
        return (
          <li
            key={name}
            aria-current={isCurrent ? 'step' : undefined}
            title={`${stateLabel(name)} (${name})${reached ? `, reached ${new Date(reached).toLocaleString()}` : ''}`}
            className="flex min-w-0 flex-col gap-2"
          >
            <span
              className={cn(
                'h-1.5 rounded-full transition-[background-color] duration-150',
                visited && 'bg-done/60',
                isCurrent && currentTone(name),
                !visited && !isCurrent && 'bg-border-strong/80',
              )}
              aria-hidden
            />
            <span
              className={cn(
                'truncate text-[11.5px] leading-tight',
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
