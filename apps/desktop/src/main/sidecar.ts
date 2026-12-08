// SidecarManager (plan §5, §6): one `ratchet serve --sidecar` per open
// workspace. The token travels as the first line of stdin and never via
// argv or env; the sidecar answers with one JSON ready line; closing its
// stdin (or this process dying) makes it kill its runner trees and exit.

import { type ChildProcessWithoutNullStreams, spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { EventEmitter } from 'node:events'
import { createInterface } from 'node:readline'

import { z } from 'zod'

import type { SidecarInfo, SidecarState } from '../shared/ipc'

const READY_TIMEOUT_MS = 30_000
const STOP_TIMEOUT_MS = 20_000
const LOG_LINES = 200
const MAX_RESTARTS = 5

const readyLine = z
  .object({
    event: z.literal('ready'),
    port: z.number().int().min(1).max(65_535),
    schema_version: z.number().int(),
    version: z.string(),
  })
  .strict()

export type Ready = z.infer<typeof readyLine>

/** The sidecar's first stdout line; anything else is a refusal message. */
export function parseReadyLine(line: string): Ready | { error: string } {
  try {
    const parsed = readyLine.safeParse(JSON.parse(line))
    if (parsed.success) return parsed.data
  } catch {
    // not JSON: an `ERROR <message>` refusal
  }
  return { error: line.trim() || 'the sidecar exited before it was ready' }
}

export interface SidecarOptions {
  binary: string
  workspace: string
  mcpSettings?: string
  /** Workspace key, for events and logs. */
  key: string
}

export interface Connection {
  port: number
  token: string
}

export class SidecarManager extends EventEmitter<{ state: [SidecarState]; ready: [Connection] }> {
  private child: ChildProcessWithoutNullStreams | null = null
  private connection: Connection | null = null
  private ready: Ready | null = null
  private current: SidecarState = 'stopped'
  private restarts = 0
  private stopping = false
  private readonly log: string[] = []

  constructor(private readonly options: SidecarOptions) {
    super()
  }

  get state(): SidecarState {
    return this.current
  }

  get pid(): number | null {
    return this.child?.pid ?? null
  }

  /** The live connection, or `null` while not ready. */
  get endpoint(): Connection | null {
    return this.current === 'ready' ? this.connection : null
  }

  info(): SidecarInfo {
    return {
      workspace: this.options.key,
      state: this.current,
      pid: this.pid,
      port: this.connection?.port ?? null,
      version: this.ready?.version ?? null,
      schemaVersion: this.ready?.schema_version ?? null,
      restarts: this.restarts,
      log: [...this.log],
    }
  }

  private setState(state: SidecarState): void {
    if (state === this.current) return
    this.current = state
    this.emit('state', state)
  }

  private record(line: string): void {
    this.log.push(line)
    if (this.log.length > LOG_LINES) this.log.splice(0, this.log.length - LOG_LINES)
  }

  /** Start the sidecar and resolve once it is ready (or reject with its refusal). */
  async start(): Promise<Connection> {
    this.stopping = false
    this.setState(this.restarts > 0 ? 'restarting' : 'starting')
    const token = randomBytes(32).toString('hex')
    const child = spawn(
      this.options.binary,
      ['serve', '--sidecar', '--workspace', this.options.workspace],
      {
        stdio: ['pipe', 'pipe', 'pipe'],
        windowsHide: true,
        env: {
          ...process.env,
          RATCHET_DESKTOP_MCP_SETTINGS: this.options.mcpSettings,
          RATCHET_DESKTOP_MCP_WORKSPACE: this.options.key,
        },
      },
    )
    this.child = child
    child.stderr.setEncoding('utf8')
    createInterface({ input: child.stderr }).on('line', (line) => this.record(line))
    child.stdin.write(`${token}\n`)

    const lines = createInterface({ input: child.stdout })
    const first = new Promise<string>((resolve) => {
      lines.once('line', resolve)
      child.once('exit', () => resolve(''))
      child.once('error', (err) => resolve(`ERROR cannot start ${this.options.binary}: ${err.message}`))
    })
    const timeout = new Promise<string>((resolve) =>
      setTimeout(() => resolve('the sidecar did not become ready in time'), READY_TIMEOUT_MS),
    )
    const outcome = parseReadyLine(await Promise.race([first, timeout]))
    // Later stdout lines are not part of the protocol; keep draining them.
    lines.on('line', (line) => this.record(line))

    if ('error' in outcome) {
      this.record(outcome.error)
      child.kill()
      this.child = null
      this.setState('failed')
      throw new Error(outcome.error)
    }
    this.ready = outcome
    this.connection = { port: outcome.port, token }
    child.once('exit', (code, signal) => this.exited(child, code, signal))
    if (child.exitCode !== null || child.signalCode !== null) {
      this.exited(child, child.exitCode, child.signalCode)
      throw new Error('the sidecar exited right after it was ready')
    }
    this.setState('ready')
    this.emit('ready', this.connection)
    return this.connection
  }

  private exited(child: ChildProcessWithoutNullStreams, code: number | null, signal: string | null): void {
    if (child !== this.child) return
    this.child = null
    this.connection = null
    this.record(`sidecar exited (code ${code}, signal ${signal})`)
    if (this.stopping) {
      this.setState('stopped')
      return
    }
    if (this.restarts >= MAX_RESTARTS) {
      this.setState('failed')
      return
    }
    this.restarts += 1
    const delay = Math.min(500 * 2 ** (this.restarts - 1), 8_000)
    setTimeout(() => {
      if (!this.stopping) this.start().catch(() => undefined)
    }, delay)
    this.setState('restarting')
  }

  /** Restart on request: stop, then start with a fresh token. */
  async restart(): Promise<Connection> {
    await this.stop()
    this.restarts += 1
    return this.start()
  }

  /** Close stdin (the sidecar's shutdown signal); kill it if it lingers. */
  async stop(): Promise<void> {
    this.stopping = true
    const child = this.child
    if (!child) {
      this.setState('stopped')
      return
    }
    const exited = new Promise<void>((resolve) => child.once('exit', () => resolve()))
    child.stdin.end()
    const timer = setTimeout(() => child.kill(), STOP_TIMEOUT_MS)
    await exited
    clearTimeout(timer)
    this.child = null
    this.connection = null
    this.setState('stopped')
  }
}
