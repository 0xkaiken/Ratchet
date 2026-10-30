// Small building blocks shared by every screen (design §5): literal
// state badges, short ids, error and empty states, page headers.

import { Check, Copy } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { cn, shortId } from '@/lib/utils'

type Tone = 'progress' | 'done' | 'attention' | 'failed' | 'neutral'

const TONE: Record<Tone, string> = {
  progress: 'border-progress text-progress',
  done: 'border-done text-done',
  attention: 'border-attention text-attention',
  failed: 'border-failed text-failed',
  neutral: 'border-border text-muted',
}

/** The tone of a literal state word; the word itself is always shown. */
export function toneOf(state: string): Tone {
  if (['done', 'succeeded', 'complete', 'accepted', 'passed', 'open', 'ready'].includes(state)) return 'done'
  if (['approval_required', 'escalated', 'needs_human', 'pending', 'restarting'].includes(state)) return 'attention'
  if (['failed', 'refused', 'rejected', 'cancelled', 'error'].includes(state)) return 'failed'
  if (['running', 'starting', 'implementing', 'verifying', 'reviewing'].includes(state)) return 'progress'
  return 'neutral'
}

export function StateBadge({ state, tone }: { state: string; tone?: Tone }) {
  return (
    <span
      data-state={state}
      className={cn(
        'inline-flex h-5 items-center rounded border px-1.5 font-mono text-[12px] whitespace-nowrap',
        TONE[tone ?? toneOf(state)],
      )}
    >
      {state}
    </span>
  )
}

/** A full id shown as its first 8 characters, with a copy button. */
export function Id({ id }: { id: string }) {
  const [copied, setCopied] = useState(false)
  return (
    <span className="inline-flex items-center gap-1 font-mono text-muted" title={id}>
      {shortId(id)}
      <button
        type="button"
        aria-label={`Copy ${id}`}
        className="rounded p-0.5 hover:bg-background"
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
    <p role="alert" className="rounded-md border border-failed px-3 py-2 font-mono text-[12px] text-failed">
      {code && <strong className="mr-2">{code}</strong>}
      {message ?? String(error)}
    </p>
  )
}

export const Empty = ({ children }: { children: ReactNode }) => <p className="text-muted">{children}</p>

export const Loading = () => <p className="text-muted">Loading…</p>

export function PageHeader({ title, meta, actions }: { title: ReactNode; meta?: ReactNode; actions?: ReactNode }) {
  return (
    <header className="mb-4 flex items-start justify-between gap-4">
      <div className="min-w-0">
        <h1 className="truncate text-lg font-semibold">{title}</h1>
        {meta && <div className="mt-0.5 flex flex-wrap items-center gap-2 text-muted">{meta}</div>}
      </div>
      {actions && <div className="flex shrink-0 gap-2">{actions}</div>}
    </header>
  )
}

export function Section({ title, actions, children }: { title: string; actions?: ReactNode; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      <div className="flex items-center justify-between">
        <h2 className="font-medium text-muted">{title}</h2>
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

export const List = ({ children }: { children: ReactNode }) => (
  <ul className="divide-y divide-border rounded-md border border-border bg-surface">{children}</ul>
)

/** Stored timestamps, shown in local time. */
export function When({ at }: { at: string | null }) {
  if (!at) return <span className="text-muted">—</span>
  const date = new Date(at)
  return (
    <time dateTime={at} title={at} className="text-muted">
      {Number.isNaN(date.getTime()) ? at : date.toLocaleString()}
    </time>
  )
}
