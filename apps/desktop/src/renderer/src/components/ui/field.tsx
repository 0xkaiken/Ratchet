import type { InputHTMLAttributes, ReactNode, SelectHTMLAttributes, TextareaHTMLAttributes } from 'react'

import { cn } from '@/lib/utils'

export const control =
  'w-full rounded-[5px] border border-border-strong bg-well px-3 py-1.5 text-[13px] text-foreground transition-[background-color,border-color,color] duration-140 placeholder:text-faint hover:border-faint/75 focus-visible:border-accent focus-visible:bg-surface focus-visible:outline-2 focus-visible:outline-accent/25 disabled:opacity-50 aria-invalid:border-failed'

export function Field({
  label,
  hint,
  error,
  children,
}: {
  label: string
  hint?: ReactNode
  error?: ReactNode
  children: ReactNode
}) {
  return (
    <label className="flex min-w-0 flex-col gap-1.5">
      <span className="text-[12px] font-medium text-foreground/90">{label}</span>
      {children}
      {error ? (
        <span className="text-[12px] text-failed">{error}</span>
      ) : (
        hint && <span className="text-pretty text-[12px] text-muted">{hint}</span>
      )}
    </label>
  )
}

export const Input = ({ className, ...props }: InputHTMLAttributes<HTMLInputElement>) => (
  <input className={cn(control, 'h-8.5', className)} {...props} />
)

export const Textarea = ({ className, ...props }: TextareaHTMLAttributes<HTMLTextAreaElement>) => (
  <textarea className={cn(control, 'min-h-24 resize-y leading-relaxed', className)} {...props} />
)

export const Select = ({ className, ...props }: SelectHTMLAttributes<HTMLSelectElement>) => (
  <select className={cn(control, 'ratchet-select h-8.5 py-0', className)} {...props} />
)
