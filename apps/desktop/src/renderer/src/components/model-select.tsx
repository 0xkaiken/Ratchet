import { useId } from 'react'

import { Select } from '@/components/ui/field'
import { useAgentModels } from '@/lib/queries'

export function ModelSelect({ workspace, agent, label, value, onChange, fallback, configured, disabled, emptyLabel, className }: {
  workspace: string
  agent: string
  label: string
  value: string
  onChange: (value: string) => void
  fallback?: string
  configured?: string
  disabled?: boolean
  /** The empty choice, where there is nothing for it to fall back to. */
  emptyLabel?: string
  className?: string
}) {
  const hintId = useId()
  const catalog = useAgentModels(workspace, agent)
  const options = new Map(catalog.data?.map((model) => [model.id, model.label]))
  // The catalog's own name for the model the default resolves to.
  const fallbackLabel = fallback && (options.get(fallback) ?? fallback)
  if (configured && !options.has(configured)) options.set(configured, `${configured} (configured)`)
  if (value && !options.has(value)) options.set(value, `${value} (saved)`)
  const hint = agent && (catalog.isError
    ? catalog.error.message
    : catalog.isFetching ? 'Loading models…' : options.size === 0 ? 'No models were returned.' : '')
  return (
    <div className="min-w-0">
      <Select
        aria-label={label}
        aria-describedby={hint ? hintId : undefined}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        disabled={disabled || !agent}
        className={className}
      >
        <option value="">{fallbackLabel ? `Default: ${fallbackLabel}` : (emptyLabel ?? 'Agent default')}</option>
        {[...options].map(([id, name]) => <option key={id} value={id}>{name}</option>)}
      </Select>
      {hint && <p id={hintId} className="mt-1 text-[12px] text-muted" role="status">{hint}</p>}
    </div>
  )
}
