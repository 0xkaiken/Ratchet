// The task state rail (design §4): the nine states in order, visited ones
// filled, the current one ringed, each named literally.

import { TASK_STATES, type Transition } from '@/lib/types'
import { cn } from '@/lib/utils'

export function StateRail({ state, transitions = [] }: { state: string; transitions?: Transition[] }) {
  const current = TASK_STATES.indexOf(state as (typeof TASK_STATES)[number])
  const at = new Map(transitions.map((t) => [t.to, t.at]))
  return (
    <ol className="flex flex-wrap items-center gap-1" aria-label="Task state">
      {TASK_STATES.map((name, index) => {
        const visited = index < current
        const isCurrent = index === current
        return (
          <li key={name} className="flex items-center gap-1">
            <span
              aria-current={isCurrent ? 'step' : undefined}
              title={at.get(name) ?? undefined}
              className={cn(
                'flex h-6 items-center gap-1.5 rounded-full border px-2 font-mono text-[11.5px]',
                visited && 'border-done text-done',
                isCurrent &&
                  (name === 'done'
                    ? 'border-done bg-done text-white'
                    : name === 'approval_required'
                      ? 'border-attention bg-attention text-white'
                      : 'border-progress bg-progress text-white'),
                !visited && !isCurrent && 'border-dashed border-border text-muted',
              )}
            >
              <span
                className={cn('size-1.5 rounded-full', visited || isCurrent ? 'bg-current' : 'border border-current')}
                aria-hidden
              />
              {name}
            </span>
            {index < TASK_STATES.length - 1 && <span className="text-border" aria-hidden>›</span>}
          </li>
        )
      })}
    </ol>
  )
}
