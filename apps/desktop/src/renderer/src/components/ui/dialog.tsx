// A modal on the native <dialog> element: the browser traps focus, closes
// on Escape and renders the backdrop. (Radix's dialog locks scrolling by
// injecting a <style> element, which the CSP refuses.)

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
        'overlay m-auto max-h-[calc(100vh-64px)] w-[min(560px,calc(100vw-32px))] rounded-lg border border-border bg-surface p-0 text-foreground',
        className,
      )}
    >
      {open && (
        <div className="flex flex-col gap-4 p-5">
          <header className="flex items-start justify-between gap-4">
            <div>
              <h2 className="text-[15px] font-semibold tracking-tight">{title}</h2>
              {description && <p className="mt-1 text-muted">{description}</p>}
            </div>
            <button
              type="button"
              aria-label="Close"
              className="-mt-1 -mr-1 rounded-md p-1.5 text-muted transition-colors hover:bg-subtle hover:text-foreground focus-visible:outline-2 focus-visible:outline-accent"
              onClick={onClose}
            >
              <X size={15} />
            </button>
          </header>
          {children}
        </div>
      )}
    </dialog>
  )
}
