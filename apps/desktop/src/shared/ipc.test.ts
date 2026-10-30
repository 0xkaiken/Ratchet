import { describe, expect, it } from 'vitest'

import { identity, relayRequests, relaySchemas } from './ipc'
import { RELAY_METHODS } from './methods'

const workspace = '0123456789abcdef'

describe('IPC schemas', () => {
  it('cover every relay method', () => {
    expect(Object.keys(relaySchemas).sort()).toEqual([...RELAY_METHODS].sort())
    expect(Object.keys(relayRequests).sort()).toEqual([...RELAY_METHODS].sort())
  })

  it('take bare human identities only', () => {
    expect(identity.safeParse('utku').success).toBe(true)
    for (const bad of ['', 'utku sahin', 'human:utku', 'a\tb']) {
      expect(identity.safeParse(bad).success).toBe(false)
    }
    expect(relaySchemas.approve.safeParse({ workspace, taskId: 'abc', by: 'human:x' }).success).toBe(false)
  })

  it('refuse unknown workspaces and extra keys', () => {
    expect(relaySchemas.status.safeParse({ workspace: '../etc' }).success).toBe(false)
    expect(relaySchemas.status.safeParse({ workspace, token: 'x' }).success).toBe(false)
  })
})

describe('REST mapping', () => {
  it('encodes path segments and fills defaults', () => {
    expect(relayRequests.room(relaySchemas.room.parse({ workspace, id: 'a/b c' }))).toEqual({
      method: 'GET',
      path: '/v1/rooms/a%2Fb%20c',
    })
    expect(relayRequests.startContinue(relaySchemas.startContinue.parse({ workspace }))).toEqual({
      method: 'POST',
      path: '/v1/operations/continue',
      body: { task_id: null, settle_interrupted: false },
    })
    expect(
      relayRequests.startAsk(relaySchemas.startAsk.parse({ workspace, agent: 'gpt', prompt: 'hi' })),
    ).toMatchObject({ body: { role: 'researcher', model: null } })
  })
})
