import type { ReactNode, TdHTMLAttributes, ThHTMLAttributes } from 'react'

import { cn } from '@/lib/utils'

/** A bordered data table: a quiet header row, hairlines between rows. */
export const Table = ({ children }: { children: ReactNode }) => (
  <div className="overflow-x-auto rounded-lg border border-border">
    <table className="w-full border-collapse text-left">{children}</table>
  </div>
)

export const Th = ({ className, ...props }: ThHTMLAttributes<HTMLTableCellElement>) => (
  <th className={cn('h-9 bg-subtle px-3.5 text-[12px] font-medium whitespace-nowrap text-muted', className)} {...props} />
)

export const Td = ({ className, ...props }: TdHTMLAttributes<HTMLTableCellElement>) => (
  <td className={cn('h-11 px-3.5 whitespace-nowrap', className)} {...props} />
)
