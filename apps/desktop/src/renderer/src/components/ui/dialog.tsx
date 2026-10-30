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
  children,
  className,
}: {
  open: boolean
  onClose: () => void
  title: string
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
        'm-auto w-[min(560px,calc(100vw-32px))] rounded-md border border-border bg-surface p-0 text-foreground backdrop:bg-black/40',
        className,
      )}
    >
      {open && (
        <div className="flex flex-col gap-4 p-4">
          <header className="flex items-center justify-between">
            <h2 className="text-[15px] font-semibold">{title}</h2>
            <button type="button" aria-label="Close" className="rounded p-1 hover:bg-background" onClick={onClose}>
              <X size={15} />
            </button>
          </header>
          {children}
        </div>
      )}
    </dialog>
  )
}
