import { cn } from '@/lib/utils'

/** A small set of exclusive choices, rendered as a crisp technical toggle bar. */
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
    <div
      role="group"
      aria-label={label}
      className="inline-flex w-fit divide-x divide-border overflow-hidden rounded-[5px] border border-border-strong bg-well"
    >
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          aria-pressed={value === option.value}
          onClick={() => onChange(option.value)}
          className={cn(
            'h-7 px-3 text-[12px] font-medium whitespace-nowrap text-muted transition-[background-color,color] duration-140 hover:text-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent',
            value === option.value && 'bg-foreground/[0.09] text-foreground',
          )}
        >
          {option.label}
        </button>
      ))}
    </div>
  )
}
