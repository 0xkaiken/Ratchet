import type { ReactNode, TdHTMLAttributes, ThHTMLAttributes } from 'react'

import { cn } from '@/lib/utils'

/** Open architectural ledger table: sits directly on the canvas with crisp hairline rows. */
export const Table = ({ children }: { children: ReactNode }) => (
  <div className="overflow-x-auto border-y border-border">
    <table className="w-full border-collapse text-left">{children}</table>
  </div>
)

export const Th = ({ className, ...props }: ThHTMLAttributes<HTMLTableCellElement>) => (
  <th
    className={cn(
      'h-9 border-b border-border px-3 text-[11.5px] font-medium whitespace-nowrap text-faint first:pl-1 last:pr-1',
      className,
    )}
    {...props}
  />
)

export const Td = ({ className, ...props }: TdHTMLAttributes<HTMLTableCellElement>) => (
  <td className={cn('h-11 px-3 whitespace-nowrap first:pl-1 last:pr-1', className)} {...props} />
)
