// App settings in `<userData>/settings.json`: the explicitly saved
// identity, theme, Room model defaults and recent workspaces.

import { randomUUID } from 'node:crypto'
import { readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'

import { type Settings, mcpServers, roomModelDefaults } from '../shared/ipc'

const RECENT = 10

/** One entry per folder, however its path was spelled (`C:/x` and `C:\x`). */
const folderKey = (path: string): string =>
  process.platform === 'win32' ? resolve(path).toLowerCase() : resolve(path)

function uniqueRecent(recent: Settings['recent']): Settings['recent'] {
  const seen = new Set<string>()
  return recent.filter((entry) => {
    const key = folderKey(entry.path)
    if (seen.has(key)) return false
    seen.add(key)
    return true
  })
}

const defaults = (): Settings => ({ identity: null, theme: 'system', recent: [], roomModelDefaults: {}, mcpServers: {} })

export class SettingsStore {
  readonly file: string
  private value: Settings
  /** Called after every change (the window chrome follows the theme). */
  onChange: ((settings: Settings) => void) | null = null

  constructor(userData: string) {
    this.file = join(userData, 'settings.json')
    this.value = this.load()
  }

  private load(): Settings {
    try {
      const parsed = JSON.parse(readFileSync(this.file, 'utf8')) as Partial<Settings>
      return {
        ...defaults(),
        ...parsed,
        recent: Array.isArray(parsed.recent) ? uniqueRecent(parsed.recent) : [],
        roomModelDefaults: roomModelDefaults.safeParse(parsed.roomModelDefaults).data ?? {},
        mcpServers: mcpServers.safeParse(parsed.mcpServers).data ?? {},
      }
    } catch {
      return defaults()
    }
  }

  get(): Settings {
    return structuredClone(this.value)
  }

  update(patch: Partial<Settings>): Settings {
    const next = { ...this.value, ...patch }
    const temporary = `${this.file}.${randomUUID()}.tmp`
    try {
      writeFileSync(temporary, `${JSON.stringify(next, null, 2)}\n`, { flag: 'wx', mode: 0o600 })
      renameSync(temporary, this.file)
    } finally {
      rmSync(temporary, { force: true })
    }
    this.value = next
    this.onChange?.(this.get())
    return this.get()
  }

  remember(path: string): void {
    const recent = uniqueRecent([
      { path: resolve(path), openedAt: new Date().toISOString() },
      ...this.value.recent,
    ]).slice(0, RECENT)
    this.update({ recent })
  }
}
