// The human identity every deliberate action records as `human:<name>`
// (design §6): prefilled only from an identity the user saved in
// Settings, always visible and editable, validated like the CLI.

import { useEffect, useState } from 'react'

import { identity as identitySchema } from '../../../shared/ipc'
import { Field, Input } from '@/components/ui/field'
import { useSettings } from '@/lib/queries'

export function useIdentity(): [string, (value: string) => void, string | null] {
  const settings = useSettings()
  const [value, setValue] = useState('')
  const saved = settings.data?.identity ?? null
  useEffect(() => {
    if (saved) setValue((current) => current || saved)
  }, [saved])
  const parsed = identitySchema.safeParse(value)
  const error = value === '' ? null : parsed.success ? null : (parsed.error.issues[0]?.message ?? 'invalid')
  return [value, setValue, error]
}

export function IdentityField({
  value,
  onChange,
  error,
}: {
  value: string
  onChange: (value: string) => void
  error: string | null
}) {
  return (
    <Field
      label="Recorded as"
      hint={error ?? (value ? `human:${value}` : 'A bare name, recorded as human:<name>.')}
    >
      <Input
        value={value}
        onChange={(event) => onChange(event.target.value)}
        placeholder="your name"
        aria-invalid={error !== null}
        name="identity"
      />
    </Field>
  )
}

export const validIdentity = (value: string): boolean => identitySchema.safeParse(value).success
