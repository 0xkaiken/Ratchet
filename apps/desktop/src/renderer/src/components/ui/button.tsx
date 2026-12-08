import { type VariantProps, cva } from 'class-variance-authority'
import type { ButtonHTMLAttributes } from 'react'

import { cn } from '@/lib/utils'

export const buttonVariants = cva(
  'inline-flex shrink-0 items-center justify-center gap-1.5 rounded-[5px] text-[13px] font-medium whitespace-nowrap transition-[background-color,border-color,color,transform] duration-140 ease-out select-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent active:scale-[0.985] disabled:pointer-events-none disabled:opacity-45',
  {
    variants: {
      variant: {
        primary:
          'bg-primary text-primary-foreground shadow-[inset_0_1px_0_rgb(255_255_255/0.24)] hover:bg-primary/88',
        secondary:
          'border border-border-strong bg-elevated text-foreground hover:border-faint/80 hover:bg-subtle',
        ghost: 'text-muted hover:bg-foreground/[0.06] hover:text-foreground',
        danger:
          'border border-failed/40 bg-failed/[0.07] text-failed hover:border-failed/65 hover:bg-failed/[0.14]',
      },
      size: {
        sm: 'h-7 px-2.5 text-[12.5px]',
        md: 'h-8.5 px-3.5',
        icon: 'size-7.5',
      },
    },
    defaultVariants: { variant: 'secondary', size: 'md' },
  },
)

export function Button({
  className,
  variant,
  size,
  type = 'button',
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & VariantProps<typeof buttonVariants>) {
  return <button type={type} className={cn(buttonVariants({ variant, size }), className)} {...props} />
}
