// SettingsStore: every change reaches the listener (the window chrome
// follows the theme through it), and a folder is remembered once.

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

import { afterEach, describe, expect, it } from 'vitest'

import type { Settings } from '../shared/ipc'
import { SettingsStore } from './settings'

const dirs: string[] = []
function profile(): string {
  const dir = mkdtempSync(join(tmpdir(), 'ratchet-desktop-settings-'))
  dirs.push(dir)
  return dir
}

afterEach(() => {
  for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true })
})

describe('SettingsStore', () => {
  it('tells its listener about every change, after the file is written', () => {
    const dir = profile()
    const store = new SettingsStore(dir)
    const seen: Settings['theme'][] = []
    store.onChange = (next) => {
      expect(JSON.parse(readFileSync(join(dir, 'settings.json'), 'utf8')).theme).toBe(next.theme)
      seen.push(next.theme)
    }
    store.update({ theme: 'dark' })
    store.update({ identity: 'utku' })
    expect(seen).toEqual(['dark', 'dark'])
    expect(new SettingsStore(dir).get()).toMatchObject({ theme: 'dark', identity: 'utku' })
  })

  it('remembers a folder once, however its path is spelled', () => {
    const dir = profile()
    const store = new SettingsStore(dir)
    const folder = resolve(dir, 'demo')
    store.remember(folder)
    store.remember(resolve(dir, 'other'))
    store.remember(folder.replaceAll('\\', '/'))
    store.remember(join(dir, 'x', '..', 'demo'))
    expect(store.get().recent.map((entry) => entry.path)).toEqual([folder, resolve(dir, 'other')])
  })

  it('drops duplicate folders and unreadable selections from a stored file', () => {
    const dir = profile()
    const folder = resolve(dir, 'demo')
    writeFileSync(
      join(dir, 'settings.json'),
      JSON.stringify({
        theme: 'light',
        recent: [
          { path: folder.replaceAll('\\', '/'), openedAt: '2026-11-11T22:38:25.961Z' },
          { path: folder, openedAt: '2026-11-11T22:04:24.817Z' },
        ],
        mcpServers: { 'not-a-workspace-key': { codex: ['x'] } },
      }),
    )
    const stored = new SettingsStore(dir).get()
    expect(stored.recent).toHaveLength(1)
    expect(stored.mcpServers).toEqual({})
    expect(stored.theme).toBe('light')
  })
})
