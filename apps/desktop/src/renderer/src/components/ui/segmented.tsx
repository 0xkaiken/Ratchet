import { cn } from '@/lib/utils'

/** A small set of exclusive choices, shown side by side. */
export function Segmented<T extends string>({
  value,
  onChange,
  options,
  label,
}: {
  value: T
  onChange: (value: T) => void
  options: readonly { value: T; label: string }[]
  label: string
}) {
  return (
    <div role="group" aria-label={label} className="inline-flex w-fit gap-0.5 rounded-md bg-subtle p-0.5">
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          aria-pressed={value === option.value}
          onClick={() => onChange(option.value)}
          className={cn(
            'h-6.5 rounded-sm px-2.5 text-[12px] font-medium whitespace-nowrap text-muted transition-colors hover:text-foreground focus-visible:outline-2 focus-visible:outline-accent',
            value === option.value && 'bg-surface text-foreground shadow-[0_1px_2px_rgb(0_0_0/0.08)]',
          )}
        >
          {option.label}
        </button>
      ))}
    </div>
  )
}
