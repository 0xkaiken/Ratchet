// A full-height docked right-edge inspector drawer on the native <dialog>
// element: browser focus trap, Escape dismiss, and backdrop without looking
// like an ordinary centered popup rectangle.

import { X } from 'lucide-react'
import { type ReactNode, useEffect, useRef } from 'react'

import { cn } from '@/lib/utils'

export function Dialog({
  open,
  onClose,
  title,
  description,
  children,
  className,
}: {
  open: boolean
  onClose: () => void
  title: string
  description?: ReactNode
  children: ReactNode
  className?: string
}) {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const dialog = ref.current
    if (!dialog) return
    if (open && !dialog.open) dialog.showModal()
    if (!open && dialog.open) dialog.close()
  }, [open])
  return (
    <dialog
      ref={ref}
      onClose={onClose}
      aria-label={title}
      className={cn(
        'drawer w-[min(520px,92vw)] border-0 border-l border-border-strong bg-elevated p-0 text-foreground',
        className,
      )}
    >
      {open && (
        <div className="flex h-dvh flex-col">
          <header className="drawer-horizon relative flex shrink-0 items-start justify-between gap-4 border-b border-border px-6 pt-11 pb-5">
            <div aria-hidden className="starfield pointer-events-none absolute inset-0" />
            <div className="relative z-10 min-w-0">
              <h2 className="text-balance text-[18px] leading-6 font-semibold tracking-[-0.025em] text-foreground">
                {title}
              </h2>
              {description && <p className="mt-1.5 text-pretty text-[12.5px] leading-relaxed text-muted">{description}</p>}
            </div>
            <button
              type="button"
              aria-label="Close"
              className="relative z-10 flex size-7.5 shrink-0 items-center justify-center rounded-[5px] border border-border bg-well/70 text-muted transition-[background-color,border-color,color] duration-140 hover:border-border-strong hover:bg-subtle hover:text-foreground focus-visible:outline-2 focus-visible:outline-accent"
              onClick={onClose}
            >
              <X size={14} aria-hidden />
            </button>
          </header>
          <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-6 py-5">{children}</div>
        </div>
      )}
    </dialog>
  )
}
