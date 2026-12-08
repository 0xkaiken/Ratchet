// A sharp architectural command slate menu on the native Popover API.

import type { LucideIcon } from 'lucide-react'
import { type CSSProperties, type ReactNode, useId, useRef } from 'react'

import { cn } from '@/lib/utils'

type Close = () => void

export function Menu({
  trigger,
  children,
  label,
  align = 'start',
  className,
}: {
  /** The button's content and classes; the menu owns the button itself. */
  trigger: { className?: string; children: ReactNode; testId?: string; disabled?: boolean; label?: string }
  children: (close: Close) => ReactNode
  label: string
  align?: 'start' | 'end'
  className?: string
}) {
  const id = useId()
  const anchor = `--menu-${id.replace(/[^a-zA-Z0-9]/g, '')}`
  const ref = useRef<HTMLDivElement>(null)
  const close: Close = () => ref.current?.hidePopover()
  return (
    <>
      <button
        type="button"
        popoverTarget={id}
        aria-haspopup="menu"
        aria-label={trigger.label}
        disabled={trigger.disabled}
        data-testid={trigger.testId}
        className={trigger.className}
        style={{ anchorName: anchor } as CSSProperties}
      >
        {trigger.children}
      </button>
      <div
        ref={ref}
        id={id}
        popover="auto"
        role="menu"
        aria-label={label}
        style={
          {
            positionAnchor: anchor,
            positionArea: align === 'start' ? 'bottom span-right' : 'bottom span-left',
          } as CSSProperties
        }
        className={cn(
          'menu fixed inset-auto m-0 mt-1 min-w-60 overflow-hidden rounded-[6px] border border-border-strong bg-elevated p-0 text-foreground',
          className,
        )}
      >
        {children(close)}
      </div>
    </>
  )
}

export function MenuItem({
  icon: Icon,
  title,
  hint,
  onSelect,
  trailing,
  disabled,
}: {
  icon?: LucideIcon
  title: string
  hint?: string
  onSelect: () => void
  trailing?: ReactNode
  disabled?: boolean
}) {
  return (
    <button
      type="button"
      role="menuitem"
      disabled={disabled}
      onClick={onSelect}
      className="group flex w-full items-start gap-3 border-b border-border/60 px-3.5 py-2.5 text-left transition-[background-color,color] duration-140 last:border-b-0 hover:bg-subtle focus-visible:bg-subtle focus-visible:outline-none disabled:opacity-45"
    >
      {Icon && (
        <Icon size={14} className="mt-0.5 shrink-0 text-muted transition-colors duration-140 group-hover:text-foreground" aria-hidden />
      )}
      <span className="min-w-0 flex-1">
        <span className="block font-medium text-foreground">{title}</span>
        {hint && <span className="mt-0.5 block truncate text-[12px] text-muted">{hint}</span>}
      </span>
      {trailing}
    </button>
  )
}

export const MenuLabel = ({ children }: { children: ReactNode }) => (
  <p className="border-b border-border bg-well px-3.5 py-1.5 text-[11px] font-medium text-faint">{children}</p>
)

export const MenuSeparator = () => <hr className="m-0 border-border-strong" />
