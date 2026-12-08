// RatchetClient and EventBridge (plan §6): the only code that talks to a
// sidecar. Requests carry the bearer token; the renderer never sees the
// token, the port or the socket.

import WebSocket from 'ws'

import type { ApiResult, HttpRequest } from '../shared/ipc'
import type { Connection } from './sidecar'

/** The server's refusal body: `{"detail": {code, message}}`, `{"detail": "<text>"}` or a 422 list. */
function refusal(status: number, body: unknown): ApiResult {
  const detail = (body as { detail?: unknown } | null)?.detail
  if (detail && typeof detail === 'object' && !Array.isArray(detail)) {
    const { code, message } = detail as { code?: unknown; message?: unknown }
    return { ok: false, status, code: String(code ?? 'error'), message: String(message ?? '') }
  }
  if (Array.isArray(detail)) {
    const message = detail
      .map((item: { loc?: unknown[]; msg?: string }) => `${(item.loc ?? []).join('.')}: ${item.msg ?? ''}`)
      .join('; ')
    return { ok: false, status, code: 'invalid_request', message }
  }
  return { ok: false, status, code: 'error', message: typeof detail === 'string' ? detail : `HTTP ${status}` }
}

export async function request(connection: Connection, req: HttpRequest): Promise<ApiResult> {
  let response: Response
  try {
    response = await fetch(`http://127.0.0.1:${connection.port}${req.path}`, {
      method: req.method,
      headers: {
        authorization: `Bearer ${connection.token}`,
        ...(req.body ? { 'content-type': 'application/json' } : {}),
      },
      body: req.body ? JSON.stringify(req.body) : undefined,
    })
  } catch (err) {
    return { ok: false, status: 0, code: 'unreachable', message: (err as Error).message }
  }
  const text = await response.text()
  let body: unknown
  try {
    body = text ? JSON.parse(text) : null
  } catch {
    body = { detail: text }
  }
  return response.ok ? { ok: true, status: response.status, data: body } : refusal(response.status, body)
}

export type EventListener = (event: Record<string, unknown> & { sequence: number; type: string }) => void

/**
 * One event WebSocket per sidecar. It resumes from the last sequence seen,
 * across reconnects and sidecar restarts (gaps are valid).
 */
export class EventBridge {
  private socket: WebSocket | null = null
  private connection: Connection | null = null
  private lastSequence = 0
  private retry: NodeJS.Timeout | null = null

  constructor(private readonly listener: EventListener) {}

  get sequence(): number {
    return this.lastSequence
  }

  connect(connection: Connection): void {
    this.disconnect()
    this.connection = connection
    this.open()
  }

  private open(): void {
    const connection = this.connection
    if (!connection) return
    const socket = new WebSocket(
      `ws://127.0.0.1:${connection.port}/v1/events/ws?last_sequence=${this.lastSequence}`,
      { headers: { authorization: `Bearer ${connection.token}` } },
    )
    this.socket = socket
    socket.on('message', (data) => {
      let event: unknown
      try {
        event = JSON.parse(data.toString())
      } catch {
        return
      }
      const sequence = (event as { sequence?: unknown }).sequence
      if (typeof sequence === 'number') this.lastSequence = Math.max(this.lastSequence, sequence)
      this.listener(event as Record<string, unknown> & { sequence: number; type: string })
    })
    socket.on('error', () => undefined)
    socket.on('close', () => {
      if (this.socket !== socket || !this.connection) return
      this.socket = null
      this.retry = setTimeout(() => this.open(), 1_000)
    })
  }

  disconnect(): void {
    this.connection = null
    if (this.retry) clearTimeout(this.retry)
    this.retry = null
    const socket = this.socket
    this.socket = null
    socket?.close()
  }
}
