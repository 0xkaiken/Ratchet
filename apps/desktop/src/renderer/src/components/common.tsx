// Shared architectural primitives: sharp technical state tags, luminous plasma
// RoleOrbs, crisp monogram marks, open hairline lists, and zero-card empty states.

import { Link } from '@tanstack/react-router'
import { Check, ChevronRight, Copy, type LucideIcon, TriangleAlert } from 'lucide-react'
import { type CSSProperties, type ReactNode, useState } from 'react'

import { stateLabel } from '@/lib/labels'
import { cn, relativeTime, shortId } from '@/lib/utils'

export type Tone = 'progress' | 'done' | 'attention' | 'failed' | 'neutral'

const TONE: Record<Tone, string> = {
  progress: 'border-progress/30 bg-progress/10 text-progress',
  done: 'border-done/30 bg-done/10 text-done',
  attention: 'border-attention/35 bg-attention/10 text-attention',
  failed: 'border-failed/35 bg-failed/10 text-failed',
  neutral: 'border-border bg-well text-muted',
}

const TONE_DOT: Record<Tone, string> = {
  progress: 'bg-progress',
  done: 'bg-done',
  attention: 'bg-attention',
  failed: 'bg-failed',
  neutral: 'bg-faint',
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
 * A state as a readable technical tag. The ledger's literal word is the tooltip
 * and `data-state`, so it can always be matched against CLI output.
 */
export function StateBadge({ state, tone, className }: { state: string; tone?: Tone; className?: string }) {
  const resolved = tone ?? toneOf(state)
  return (
    <span
      data-state={state}
      title={state}
      className={cn(
        'inline-flex h-[21px] shrink-0 items-center gap-1.5 rounded-[4px] border px-2 text-[11.5px] font-medium whitespace-nowrap',
        TONE[resolved],
        className,
      )}
    >
      <span className={cn('size-1.5 shrink-0 rounded-full', TONE_DOT[resolved])} aria-hidden />
      {stateLabel(state)}
    </span>
  )
}

interface OrbTheme {
  bg: string
  glow: string
}

/** Multi-layered luminous plasma/aurora spheres contrasting with sharp planes. */
const ORB_THEMES: Record<string, OrbTheme> = {
  planner: {
    bg: 'radial-gradient(circle at 28% 24%, #fef9c3 0%, #facc15 36%, #ea8a1a 72%, #7c2d12 100%)',
    glow: '#f59e0b',
  },
  implementer: {
    bg: 'radial-gradient(circle at 28% 24%, #dbeafe 0%, #60a5fa 34%, #2563eb 70%, #172554 100%)',
    glow: '#3b82f6',
  },
  reviewer: {
    bg: 'radial-gradient(circle at 28% 24%, #dcfce7 0%, #4ade80 34%, #16a34a 70%, #052e16 100%)',
    glow: '#22c55e',
  },
  adversarial_reviewer: {
    bg: 'radial-gradient(circle at 28% 24%, #ffe4e6 0%, #fb7185 36%, #e11d48 72%, #4c0519 100%)',
    glow: '#f43f5e',
  },
  architect: {
    bg: 'radial-gradient(circle at 28% 24%, #ede9fe 0%, #a78bfa 36%, #6d28d9 72%, #2e1065 100%)',
    glow: '#8b5cf6',
  },
  critic: {
    bg: 'radial-gradient(circle at 28% 24%, #fee2e2 0%, #f87171 36%, #dc2626 72%, #450a0a 100%)',
    glow: '#ef4444',
  },
  researcher: {
    bg: 'radial-gradient(circle at 28% 24%, #e0f2fe 0%, #38bdf8 36%, #0284c7 72%, #082f49 100%)',
    glow: '#0ea5e9',
  },
  domain_expert: {
    bg: 'radial-gradient(circle at 28% 24%, #ffedd5 0%, #fb923c 36%, #ea580c 72%, #431407 100%)',
    glow: '#f97316',
  },
  repository_expert: {
    bg: 'radial-gradient(circle at 28% 24%, #ccfbf1 0%, #2dd4bf 36%, #0d9488 72%, #042f2e 100%)',
    glow: '#14b8a6',
  },
  moderator: {
    bg: 'radial-gradient(circle at 28% 24%, #f8fafc 0%, #cbd5e1 40%, #64748b 76%, #1e293b 100%)',
    glow: '#94a3b8',
  },
  participant: {
    bg: 'radial-gradient(circle at 28% 24%, #fae8ff 0%, #e879f9 36%, #a21caf 72%, #4a044e 100%)',
    glow: '#d946ef',
  },
}

const FALLBACK_THEMES: OrbTheme[] = [
  ORB_THEMES.implementer!,
  ORB_THEMES.planner!,
  ORB_THEMES.reviewer!,
  ORB_THEMES.architect!,
  ORB_THEMES.critic!,
  ORB_THEMES.researcher!,
  ORB_THEMES.repository_expert!,
]

function resolveOrb(key: string): OrbTheme {
  const clean = key.toLowerCase().replace(/^@/, '')
  const matched = ORB_THEMES[clean]
  if (matched) return matched
  let hash = 0
  for (let i = 0; i < clean.length; i += 1) hash = (hash * 31 + clean.charCodeAt(i)) >>> 0
  return FALLBACK_THEMES[hash % FALLBACK_THEMES.length] ?? ORB_THEMES.implementer!
}

/** Accent color of a role/agent, driving edge bars and ambient radial glow on `.plane-strip`. */
export function roleGlowColor(name: string): string {
  if (name.startsWith('human:')) return '#94a3b8'
  const bare = name.includes(':') ? name.slice(name.indexOf(':') + 1) : name
  return resolveOrb(bare).glow
}

/** A luminous plasma/aurora identity orb for roles/agents, or crisp ink badge for humans. */
export function RoleOrb({ name, size = 'md' }: { name: string; size?: 'sm' | 'md' | 'lg' }) {
  const human = name.startsWith('human:')
  const bare = name.includes(':') ? name.slice(name.indexOf(':') + 1) : name
  const dim = size === 'sm' ? 'size-5.5 text-[10px]' : size === 'lg' ? 'size-9 text-[13px]' : 'size-7.5 text-[11.5px]'
  if (human) {
    return (
      <span
        aria-hidden
        className={cn(
          'flex shrink-0 items-center justify-center rounded-full border border-border-strong bg-primary font-semibold text-primary-foreground uppercase',
          dim,
        )}
      >
        {bare.charAt(0) || '?'}
      </span>
    )
  }
  const theme = resolveOrb(bare)
  return (
    <span
      aria-hidden
      className={cn(
        'ratchet-orb flex shrink-0 items-center justify-center rounded-full font-semibold text-white/95 uppercase',
        dim,
      )}
      style={{ background: theme.bg, '--orb-glow': theme.glow } as CSSProperties}
    >
      <span className="drop-shadow-[0_1px_2px_rgb(0_0_0/0.55)]">{bare.charAt(0) || '?'}</span>
    </span>
  )
}

/** A sharp two-letter architectural project monogram stamp (`ratchet-core` -> `RC`). */
export function WorkspaceMonogram({ name, className }: { name: string; className?: string }) {
  const parts = name.split(/[^a-zA-Z0-9]+/).filter(Boolean)
  const first = parts[0]
  const second = parts[1]
  const letters =
    first && second
      ? `${first.charAt(0)}${second.charAt(0)}`
      : name.replace(/[^a-zA-Z0-9]/g, '').slice(0, 2) || 'WS'
  return (
    <span
      aria-hidden
      className={cn(
        'inline-flex size-6 shrink-0 items-center justify-center rounded-[4px] border border-border-strong bg-well font-mono text-[10px] font-semibold tracking-tight text-foreground/85 uppercase',
        className,
      )}
    >
      {letters}
    </span>
  )
}

/** A full id shown as its first 8 characters, with a copy button. */
export function Id({ id }: { id: string }) {
  const [copied, setCopied] = useState(false)
  return (
    <span className="group/id inline-flex items-center gap-0.5 font-mono text-[12px] text-muted tabular-nums" title={id}>
      {shortId(id)}
      <button
        type="button"
        aria-label={`Copy ${id}`}
        className="rounded-sm p-0.5 text-faint opacity-0 transition-[opacity,color] duration-140 group-hover/id:opacity-100 hover:text-foreground focus-visible:opacity-100 focus-visible:outline-2 focus-visible:outline-accent"
        onClick={() => {
          void navigator.clipboard.writeText(id).then(() => {
            setCopied(true)
            setTimeout(() => setCopied(false), 1200)
          })
        }}
      >
        {copied ? <Check size={12} aria-hidden /> : <Copy size={12} aria-hidden />}
      </button>
    </span>
  )
}

export function ErrorBox({ error }: { error: unknown }) {
  if (!error) return null
  const { code, message } = error as { code?: string; message?: string }
  return (
    <div
      role="alert"
      className="flex items-start gap-2.5 border-l-2 border-failed bg-failed/[0.08] px-3.5 py-2.5 text-failed"
    >
      <TriangleAlert size={14} className="mt-0.5 shrink-0" aria-hidden />
      <p className="min-w-0 text-pretty break-words">
        {code && <span className="mr-2 font-mono text-[12px] font-medium">{code}</span>}
        {message ?? String(error)}
      </p>
    </div>
  )
}

/** Zero-card architectural empty state: crisp left vertical rule directly on the stage. */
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
  if (!title) {
    return <p className="border-l border-border-strong py-1 pl-3 text-pretty text-[12.5px] text-faint">{children}</p>
  }
  return (
    <div className="flex flex-col items-start gap-3 border-l-2 border-border-strong py-2 pl-5">
      {Icon && <Icon size={18} className="text-muted" aria-hidden />}
      <div>
        <p className="text-balance text-[14.5px] font-medium text-foreground">{title}</p>
        {children && <p className="mt-1 max-w-[58ch] text-pretty text-muted">{children}</p>}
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
        <div className="skeleton h-7 w-64" />
      </div>
      <div className="flex flex-col gap-2">
        {Array.from({ length: rows }, (_, index) => (
          <div key={index} className="skeleton h-11" />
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
    <nav aria-label="Breadcrumb" className="mb-1.5 flex items-center gap-1 text-[12px] text-faint">
      {items.map((item, index) => (
        <span key={item.label} className="flex items-center gap-1">
          {index > 0 && <ChevronRight size={12} className="text-faint/70" aria-hidden />}
          {item.to ? (
            <Link
              to={item.to as never}
              params={item.params as never}
              className="rounded-sm transition-colors duration-140 hover:text-foreground focus-visible:outline-2 focus-visible:outline-accent"
            >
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
        <h1 className="truncate text-balance text-[24px] leading-8 font-semibold tracking-[-0.03em] text-foreground">
          {title}
        </h1>
        {meta && <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-pretty text-muted">{meta}</div>}
      </div>
      {actions && <div className="flex shrink-0 items-center gap-2 pt-0.5">{actions}</div>}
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
    <section className="flex min-w-0 flex-col gap-3">
      <div className="flex h-6 items-center justify-between gap-3">
        <h2 className="flex items-center gap-2 text-[12px] font-medium text-muted">
          {title}
          {count !== undefined && <span className="font-mono text-[11px] text-faint tabular-nums">{count}</span>}
        </h2>
        {actions}
      </div>
      {children}
    </section>
  )
}

/** Free text from the ledger, shown verbatim. */
export const Text = ({ children, className }: { children: string; className?: string }) => (
  <pre className={cn('font-sans text-pretty whitespace-pre-wrap break-words', className)}>{children}</pre>
)

/** Open hairline-divided ledger rows directly on the stage (zero card box). */
export const List = ({ children, className }: { children: ReactNode; className?: string }) => (
  <ul className={cn('divide-y divide-border border-y border-border', className)}>{children}</ul>
)

/** The classes of a clickable flush ledger row. */
export const rowLink =
  'flex min-h-11 items-center gap-3 px-2 py-2 transition-[background-color,color] duration-140 hover:bg-foreground/[0.04] focus-visible:bg-foreground/[0.04] focus-visible:outline-none'

/** Stored timestamps as relative local time; the stored value on hover. */
export function When({ at, className }: { at: string | null; className?: string }) {
  if (!at) return <span className={cn('text-faint', className)}>not yet</span>
  const date = new Date(at)
  const valid = !Number.isNaN(date.getTime())
  return (
    <time
      dateTime={at}
      title={valid ? date.toLocaleString() : at}
      className={cn('shrink-0 text-[12px] whitespace-nowrap text-faint tabular-nums', className)}
    >
      {valid ? relativeTime(date) : at}
    </time>
  )
}

/** A labelled value in a detail grid. */
export function Detail({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <dt className="text-[11.5px] font-medium text-faint">{label}</dt>
      <dd className="min-w-0 truncate tabular-nums">{children}</dd>
    </div>
  )
}

export const inlineLink =
  'font-medium text-accent underline-offset-3 transition-colors duration-140 hover:underline focus-visible:rounded-sm focus-visible:outline-2 focus-visible:outline-accent'
