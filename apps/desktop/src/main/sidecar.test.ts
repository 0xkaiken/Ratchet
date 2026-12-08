// SidecarManager against the real `ratchet` binary (a cargo build, or
// RATCHET_BIN): the stdin token, the ready line, refusals and stdin-EOF stop.

import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

import { afterEach, describe, expect, it } from 'vitest'

import { request } from './client'
import { SidecarManager, parseReadyLine } from './sidecar'

const binary =
  process.env.RATCHET_BIN ??
  resolve(__dirname, '../../../../target/debug', process.platform === 'win32' ? 'ratchet.exe' : 'ratchet')

const dirs: string[] = []
function workspace(initialized: boolean): string {
  const dir = mkdtempSync(join(tmpdir(), 'ratchet-desktop-'))
  dirs.push(dir)
  if (initialized) execFileSync(binary, ['init'], { cwd: dir })
  return dir
}

afterEach(() => {
  for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true })
})

describe('parseReadyLine', () => {
  it('accepts exactly the ready line', () => {
    expect(parseReadyLine('{"event":"ready","port":5173,"schema_version":9,"version":"0.2.0"}')).toEqual({
      event: 'ready',
      port: 5173,
      schema_version: 9,
      version: '0.2.0',
    })
  })

  it('reports anything else as a refusal', () => {
    expect(parseReadyLine('ERROR workspace is not initialized')).toEqual({
      error: 'ERROR workspace is not initialized',
    })
    expect(parseReadyLine('{"event":"ready","port":0}')).toHaveProperty('error')
    expect(parseReadyLine('')).toEqual({ error: 'the sidecar exited before it was ready' })
  })
})

describe('SidecarManager', () => {
  it('starts, serves with its own token, and stops on stdin EOF', async () => {
    const sidecar = new SidecarManager({ binary, workspace: workspace(true), key: 'k' })
    const states: string[] = []
    sidecar.on('state', (state) => states.push(state))
    const connection = await sidecar.start()
    expect(sidecar.state).toBe('ready')
    expect(sidecar.info()).toMatchObject({ schemaVersion: 9, port: connection.port, restarts: 0 })

    const status = await request(connection, { method: 'GET', path: '/v1/status' })
    expect(status).toMatchObject({ ok: true, status: 200 })
    const refused = await request({ ...connection, token: 'wrong' }, { method: 'GET', path: '/v1/status' })
    expect(refused).toMatchObject({ ok: false, status: 401, code: 'unauthorized' })

    const pid = sidecar.pid
    await sidecar.stop()
    expect(sidecar.state).toBe('stopped')
    expect(states).toEqual(['starting', 'ready', 'stopped'])
    expect(() => process.kill(pid ?? 0, 0)).toThrow()
  })

  it('rejects with the sidecar refusal for an uninitialized folder', async () => {
    const sidecar = new SidecarManager({ binary, workspace: workspace(false), key: 'k' })
    await expect(sidecar.start()).rejects.toThrow('ERROR workspace is not initialized')
    expect(sidecar.state).toBe('failed')
  })

  it('rejects when the binary is missing', async () => {
    const sidecar = new SidecarManager({ binary: join(tmpdir(), 'no-such-ratchet'), workspace: '.', key: 'k' })
    await expect(sidecar.start()).rejects.toThrow(/cannot start/)
  })

  it('restarts after an unexpected exit', async () => {
    const sidecar = new SidecarManager({ binary, workspace: workspace(true), key: 'k' })
    await sidecar.start()
    const restarted = new Promise<void>((done) => sidecar.once('ready', () => done()))
    process.kill(sidecar.pid ?? 0)
    await restarted
    expect(sidecar.info().restarts).toBe(1)
    await sidecar.stop()
  })
})
