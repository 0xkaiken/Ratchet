// Open workspaces, each with its own sidecar and event bridge (plan §5:
// one sidecar per open workspace).

import { execFile } from 'node:child_process'
import { createHash } from 'node:crypto'
import { EventEmitter } from 'node:events'
import { basename, resolve } from 'node:path'
import { promisify } from 'node:util'

import type { SidecarInfo, SidecarState, WorkspaceInfo } from '../shared/ipc'
import { EventBridge } from './client'
import { type Connection, SidecarManager } from './sidecar'

const run = promisify(execFile)

interface Entry {
  path: string
  name: string
  sidecar: SidecarManager
  bridge: EventBridge
}

export class Workspaces extends EventEmitter<{
  event: [workspace: string, event: Record<string, unknown>]
  state: [workspace: string, state: SidecarState]
}> {
  private readonly entries = new Map<string, Entry>()

  constructor(private readonly binary: string, private readonly mcpSettings: string) {
    super()
  }

  static key(path: string): string {
    return createHash('sha256').update(resolve(path)).digest('hex').slice(0, 16)
  }

  list(): WorkspaceInfo[] {
    return [...this.entries].map(([key, entry]) => ({
      key,
      path: entry.path,
      name: entry.name,
      state: entry.sidecar.state,
    }))
  }

  /** The folder of an open workspace. */
  path(key: string): string | null {
    return this.entries.get(key)?.path ?? null
  }

  connection(key: string): Connection | null {
    return this.entries.get(key)?.sidecar.endpoint ?? null
  }

  info(key: string): SidecarInfo | null {
    return this.entries.get(key)?.sidecar.info() ?? null
  }

  pids(): number[] {
    return [...this.entries.values()].flatMap((entry) => (entry.sidecar.pid ? [entry.sidecar.pid] : []))
  }

  /** Open an initialized workspace: start its sidecar and event stream. */
  async open(path: string): Promise<WorkspaceInfo> {
    const absolute = resolve(path)
    const key = Workspaces.key(absolute)
    let entry = this.entries.get(key)
    if (!entry) {
      const sidecar = new SidecarManager({ binary: this.binary, workspace: absolute, key, mcpSettings: this.mcpSettings })
      const bridge = new EventBridge((event) => this.emit('event', key, event))
      sidecar.on('state', (state) => this.emit('state', key, state))
      sidecar.on('ready', (connection) => bridge.connect(connection))
      entry = { path: absolute, name: basename(absolute) || absolute, sidecar, bridge }
      this.entries.set(key, entry)
      try {
        await sidecar.start()
      } catch (err) {
        this.entries.delete(key)
        throw err
      }
    }
    return { key, path: entry.path, name: entry.name, state: entry.sidecar.state }
  }

  /** `ratchet init` in `path` with the bundled binary, then open it. */
  async init(path: string): Promise<WorkspaceInfo> {
    try {
      await run(this.binary, ['init'], { cwd: path, windowsHide: true })
    } catch (err) {
      const { stdout, message } = err as { stdout?: string; message: string }
      throw new Error((stdout ?? '').trim() || message, { cause: err })
    }
    return this.open(path)
  }

  async restart(key: string): Promise<void> {
    await this.entries.get(key)?.sidecar.restart()
  }

  async close(key: string): Promise<void> {
    const entry = this.entries.get(key)
    if (!entry) return
    this.entries.delete(key)
    entry.bridge.disconnect()
    await entry.sidecar.stop()
  }

  async closeAll(): Promise<void> {
    await Promise.all([...this.entries.keys()].map((key) => this.close(key)))
  }
}
