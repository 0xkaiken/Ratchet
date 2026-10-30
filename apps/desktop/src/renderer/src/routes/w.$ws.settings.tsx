import { useMutation, useQueryClient } from '@tanstack/react-query'
import { createFileRoute } from '@tanstack/react-router'
import { useEffect, useState } from 'react'

import { identity as identitySchema } from '../../../shared/ipc'
import { ErrorBox, PageHeader } from '@/components/common'
import { Button } from '@/components/ui/button'
import { Field, Input, Select } from '@/components/ui/field'
import { useSettings } from '@/lib/queries'
import { relay, unwrap } from '@/lib/relay'

export const Route = createFileRoute('/w/$ws/settings')({ component: SettingsScreen })

function SettingsScreen() {
  const settings = useSettings()
  const queries = useQueryClient()
  const [identity, setIdentity] = useState('')
  const [theme, setTheme] = useState<'system' | 'light' | 'dark'>('system')
  useEffect(() => {
    if (settings.data) {
      setIdentity(settings.data.identity ?? '')
      setTheme(settings.data.theme)
    }
  }, [settings.data])
  const valid = identity === '' || identitySchema.safeParse(identity).success
  const save = useMutation({
    mutationFn: () => unwrap(relay().setSettings({ identity: identity || null, theme })),
    onSuccess: () => {
      void queries.invalidateQueries({ queryKey: ['settings'] })
      const dark = theme === 'dark' || (theme === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches)
      document.documentElement.classList.toggle('dark', dark)
    },
  })
  return (
    <div className="flex max-w-xl flex-col gap-4">
      <PageHeader title="Settings" />
      <form
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault()
          save.mutate()
        }}
      >
        <Field
          label="Your identity"
          hint={
            valid
              ? 'Prefills the "recorded as" field of approvals, freezes and Room requests. Every action still shows it before it is recorded. Empty: never prefilled.'
              : 'A bare name: no spaces or colons.'
          }
        >
          <Input value={identity} onChange={(e) => setIdentity(e.target.value)} placeholder="not set" />
        </Field>
        <Field label="Theme">
          <Select value={theme} onChange={(e) => setTheme(e.target.value as typeof theme)}>
            <option value="system">follow the OS</option>
            <option value="light">light</option>
            <option value="dark">dark</option>
          </Select>
        </Field>
        <div>
          <Button type="submit" variant="primary" disabled={!valid || save.isPending}>
            Save
          </Button>
        </div>
      </form>
      <ErrorBox error={save.error} />
    </div>
  )
}
