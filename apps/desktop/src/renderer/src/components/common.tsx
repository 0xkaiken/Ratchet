// Small building blocks shared by every screen (design §5): state
// badges, short ids, error, empty and loading states, page headers.

import { Link } from '@tanstack/react-router'
import { Check, ChevronRight, Copy, type LucideIcon, TriangleAlert } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { stateLabel } from '@/lib/labels'
import { cn, relativeTime, shortId } from '@/lib/utils'

export type Tone = 'progress' | 'done' | 'attention' | 'failed' | 'neutral'

const TONE: Record<Tone, string> = {
  progress: 'bg-progress/12 text-progress',
  done: 'bg-done/12 text-done',
  attention: 'bg-attention/14 text-attention',
  failed: 'bg-failed/12 text-failed',
  neutral: 'bg-subtle text-muted',
}

/** The tone of a literal state word. */
export function toneOf(state: string): Tone {
  if (['done', 'succeeded', 'complete', 'accepted', 'passed', 'open', 'ready', 'configured'].includes(state)) return 'done'
  if (['approval_required', 'escalated', 'needs_human', 'pending', 'restarting', 'not configured'].includes(state))
    return 'attention'
  if (['failed', 'refused', 'rejected', 'cancelled', 'error'].includes(state)) return 'failed'
  if (['running', 'starting', 'implementing', 'verifying', 'reviewing'].includes(state)) return 'progress'
  return 'neutral'
}

/**
 * A state as a readable label. The ledger's literal word is the tooltip
 * and `data-state`, so it can always be matched against CLI output.
 */
export function StateBadge({ state, tone, className }: { state: string; tone?: Tone; className?: string }) {
  return (
    <span
      data-state={state}
      title={state}
      className={cn(
        'inline-flex h-[22px] shrink-0 items-center rounded-full px-2 text-[12px] font-medium whitespace-nowrap',
        TONE[tone ?? toneOf(state)],
        className,
      )}
    >
      {stateLabel(state)}
    </span>
  )
}

/** A full id shown as its first 8 characters, with a copy button. */
export function Id({ id }: { id: string }) {
  const [copied, setCopied] = useState(false)
  return (
    <span className="group/id inline-flex items-center gap-0.5 font-mono text-[12px] text-muted" title={id}>
      {shortId(id)}
      <button
        type="button"
        aria-label={`Copy ${id}`}
        className="rounded-sm p-0.5 text-faint opacity-0 transition-opacity group-hover/id:opacity-100 hover:text-foreground focus-visible:opacity-100"
        onClick={() => {
          void navigator.clipboard.writeText(id).then(() => {
            setCopied(true)
            setTimeout(() => setCopied(false), 1200)
          })
        }}
      >
        {copied ? <Check size={12} /> : <Copy size={12} />}
      </button>
    </span>
  )
}

export function ErrorBox({ error }: { error: unknown }) {
  if (!error) return null
  const { code, message } = error as { code?: string; message?: string }
  return (
    <div role="alert" className="flex items-start gap-2 rounded-md bg-failed/10 px-3 py-2 text-failed">
      <TriangleAlert size={14} className="mt-0.5 shrink-0" aria-hidden />
      <p className="min-w-0 break-words">
        {code && <span className="mr-2 font-mono text-[12px] font-medium">{code}</span>}
        {message ?? String(error)}
      </p>
    </div>
  )
}

/** An empty screen or section: what belongs here and how to fill it. */
export function Empty({
  children,
  icon: Icon,
  title,
  action,
}: {
  children?: ReactNode
  icon?: LucideIcon
  title?: string
  action?: ReactNode
}) {
  if (!title) return <p className="py-1 text-muted">{children}</p>
  return (
    <div className="flex flex-col items-start gap-3 rounded-lg border border-dashed border-border-strong px-6 py-8">
      {Icon && (
        <span className="flex size-9 items-center justify-center rounded-md bg-subtle text-muted">
          <Icon size={18} aria-hidden />
        </span>
      )}
      <div>
        <p className="text-[14px] font-medium">{title}</p>
        {children && <p className="mt-0.5 max-w-[60ch] text-muted">{children}</p>}
      </div>
      {action}
    </div>
  )
}

/** Placeholder rows in the shape of the list that is loading. */
export function Loading({ rows = 4 }: { rows?: number }) {
  return (
    <div className="flex max-w-5xl flex-col gap-6" role="status" aria-label="Loading">
      <div className="flex flex-col gap-2">
        <div className="skeleton h-3 w-24" />
        <div className="skeleton h-6 w-64" />
      </div>
      <div className="flex flex-col gap-2">
        {Array.from({ length: rows }, (_, index) => (
          <div key={index} className="skeleton h-10" />
        ))}
      </div>
    </div>
  )
}

export interface Crumb {
  label: string
  to?: string
  params?: Record<string, string>
}

/** Where this screen sits: every level above it, as links. */
export function Breadcrumbs({ items }: { items: Crumb[] }) {
  return (
    <nav aria-label="Breadcrumb" className="mb-1.5 flex items-center gap-1 text-[12px] text-muted">
      {items.map((item, index) => (
        <span key={item.label} className="flex items-center gap-1">
          {index > 0 && <ChevronRight size={12} className="text-faint" aria-hidden />}
          {item.to ? (
            <Link to={item.to as never} params={item.params as never} className="rounded-sm hover:text-foreground">
              {item.label}
            </Link>
          ) : (
            <span>{item.label}</span>
          )}
        </span>
      ))}
    </nav>
  )
}

export function PageHeader({
  title,
  meta,
  actions,
  crumbs,
}: {
  title: ReactNode
  meta?: ReactNode
  actions?: ReactNode
  crumbs?: Crumb[]
}) {
  return (
    <header className="flex items-start justify-between gap-6">
      <div className="min-w-0">
        {crumbs && <Breadcrumbs items={crumbs} />}
        <h1 className="truncate text-[20px] leading-7 font-semibold tracking-tight">{title}</h1>
        {meta && <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-muted">{meta}</div>}
      </div>
      {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
    </header>
  )
}

export function Section({
  title,
  count,
  actions,
  children,
}: {
  title: string
  count?: number
  actions?: ReactNode
  children: ReactNode
}) {
  return (
    <section className="flex min-w-0 flex-col gap-2.5">
      <div className="flex h-6 items-center justify-between gap-3">
        <h2 className="text-[13px] font-semibold">
          {title}
          {count !== undefined && <span className="ml-1.5 font-normal text-muted">{count}</span>}
        </h2>
        {actions}
      </div>
      {children}
    </section>
  )
}

/** Free text from the ledger, shown verbatim. */
export const Text = ({ children, className }: { children: string; className?: string }) => (
  <pre className={cn('font-sans whitespace-pre-wrap break-words', className)}>{children}</pre>
)

/** A bordered group of rows; rows separate with a hairline. */
export const List = ({ children, className }: { children: ReactNode; className?: string }) => (
  <ul className={cn('divide-y divide-border overflow-hidden rounded-lg border border-border', className)}>
    {children}
  </ul>
)

/** The classes of a clickable list row. */
export const rowLink = 'flex min-h-11 items-center gap-3 px-3.5 py-2 transition-colors hover:bg-subtle'

/** Stored timestamps as relative local time; the stored value on hover. */
export function When({ at, className }: { at: string | null; className?: string }) {
  if (!at) return <span className={cn('text-faint', className)}>not yet</span>
  const date = new Date(at)
  const valid = !Number.isNaN(date.getTime())
  return (
    <time
      dateTime={at}
      title={valid ? date.toLocaleString() : at}
      className={cn('shrink-0 text-[12px] whitespace-nowrap text-muted tabular-nums', className)}
    >
      {valid ? relativeTime(date) : at}
    </time>
  )
}

/** A labelled value in a detail grid. */
export function Detail({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <dt className="text-[12px] text-muted">{label}</dt>
      <dd className="min-w-0 truncate">{children}</dd>
    </div>
  )
}

export const inlineLink = 'font-medium text-accent underline-offset-2 hover:underline'
