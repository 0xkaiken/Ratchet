// A menu on the native Popover API: the browser handles the top layer,
// light dismiss and Escape, and CSS anchor positioning places it under its
// trigger. No library, so nothing injects a <style> element (CSP).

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
          'menu fixed inset-auto m-0 mt-1.5 min-w-56 rounded-lg border border-border bg-surface p-1 text-foreground',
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
      className="flex w-full items-start gap-2.5 rounded-md px-2.5 py-2 text-left transition-colors hover:bg-subtle focus-visible:bg-subtle focus-visible:outline-none disabled:opacity-45"
    >
      {Icon && <Icon size={15} className="mt-0.5 shrink-0 text-muted" aria-hidden />}
      <span className="min-w-0 flex-1">
        <span className="block font-medium">{title}</span>
        {hint && <span className="block text-[12px] text-muted">{hint}</span>}
      </span>
      {trailing}
    </button>
  )
}

export const MenuLabel = ({ children }: { children: ReactNode }) => (
  <p className="px-2.5 pt-2 pb-1 text-[12px] text-muted">{children}</p>
)

export const MenuSeparator = () => <hr className="mx-1 my-1 border-border" />
