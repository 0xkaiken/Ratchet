// App settings in `<userData>/settings.json`: the explicitly saved
// identity, the theme and the recent workspaces. No secrets, ever.

import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

import type { Settings } from '../shared/ipc'

const RECENT = 10

const defaults = (): Settings => ({ identity: null, theme: 'system', recent: [] })

export class SettingsStore {
  private readonly file: string
  private value: Settings

  constructor(userData: string) {
    this.file = join(userData, 'settings.json')
    this.value = this.load()
  }

  private load(): Settings {
    try {
      const parsed = JSON.parse(readFileSync(this.file, 'utf8')) as Partial<Settings>
      return { ...defaults(), ...parsed, recent: Array.isArray(parsed.recent) ? parsed.recent : [] }
    } catch {
      return defaults()
    }
  }

  get(): Settings {
    return structuredClone(this.value)
  }

  update(patch: Partial<Settings>): Settings {
    this.value = { ...this.value, ...patch }
    writeFileSync(this.file, `${JSON.stringify(this.value, null, 2)}\n`)
    return this.get()
  }

  remember(path: string): void {
    const recent = [
      { path, openedAt: new Date().toISOString() },
      ...this.value.recent.filter((entry) => entry.path !== path),
    ].slice(0, RECENT)
    this.update({ recent })
  }
}
