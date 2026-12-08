// The human identity every deliberate action records as `human:<name>`
// (design §6): typed once, then remembered on this computer. It is always
// visible and editable where it is recorded, and validated like the CLI.

import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { type Settings, identity as identitySchema } from '../../../shared/ipc'
import { Field } from '@/components/ui/field'
import { useSettings } from '@/lib/queries'
import { ratchet, unwrap } from '@/lib/ratchet'
import { cn } from '@/lib/utils'

/**
 * The name for one action: the saved one until the field is edited.
 * `remember` keeps the name just used as the saved one, when none is saved
 * yet; call it once the action it was recorded with has gone through.
 */
export function useIdentity(): [string, (value: string) => void, string | null, () => void] {
  const settings = useSettings()
  const queries = useQueryClient()
  const [edited, setEdited] = useState<string | null>(null)
  const saved = settings.data?.identity ?? null
  const value = edited ?? saved ?? ''
  const parsed = identitySchema.safeParse(value)
  const error = value === '' ? null : parsed.success ? null : (parsed.error.issues[0]?.message ?? 'invalid')
  const remember = (): void => {
    if (saved !== null || !settings.data || !parsed.success) return
    void unwrap<Settings>(ratchet().setSettings({ identity: value }))
      .then((next) => queries.setQueryData(['settings'], next))
      .catch(() => undefined)
  }
  return [value, setEdited, error, remember]
}

export function IdentityField({
  value,
  onChange,
  error,
  inline = false,
}: {
  value: string
  onChange: (value: string) => void
  error: string | null
  /** One line, for a composer: the `human:` prefix sits inside the field. */
  inline?: boolean
}) {
  const input = (
    <span
      className={cn(
        'flex h-8 items-center rounded-[5px] border border-border-strong bg-well transition-[background-color,border-color] duration-140 focus-within:border-accent focus-within:bg-surface focus-within:outline-2 focus-within:outline-accent/25 hover:border-faint/75',
        error && 'border-failed',
      )}
    >
      <span className="pl-2.5 font-mono text-[12px] text-faint">human:</span>
      <input
        value={value}
        onChange={(event) => onChange(event.target.value)}
        placeholder="your-name"
        aria-invalid={error !== null}
        aria-label={inline ? 'Recorded as' : undefined}
        name="identity"
        className="h-full min-w-0 flex-1 bg-transparent pr-2.5 font-mono text-[12px] text-foreground outline-none placeholder:text-faint"
      />
    </span>
  )
  if (inline) {
    return (
      <span className="flex min-w-0 items-center gap-2" title={error ?? 'The name this is recorded under'}>
        <span className="shrink-0 text-[12px] text-faint">Recorded as</span>
        <span className="w-44">{input}</span>
      </span>
    )
  }
  return (
    <Field label="Recorded as" error={error} hint="Your name, without spaces. It is stored in the ledger with this action.">
      {input}
    </Field>
  )
}

export const validIdentity = (value: string): boolean => identitySchema.safeParse(value).success
