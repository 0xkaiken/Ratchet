import { describe, expect, it } from 'vitest'

import { identity, ratchetRequests, ratchetSchemas } from './ipc'
import { RATCHET_METHODS } from './methods'

const workspace = '0123456789abcdef'

describe('IPC schemas', () => {
  it('cover every ratchet method', () => {
    expect(Object.keys(ratchetSchemas).sort()).toEqual([...RATCHET_METHODS].sort())
    expect(Object.keys(ratchetRequests).sort()).toEqual([...RATCHET_METHODS].sort())
  })

  it('take bare human identities only', () => {
    expect(identity.safeParse('utku').success).toBe(true)
    for (const bad of ['', 'utku sahin', 'human:utku', 'a\tb']) {
      expect(identity.safeParse(bad).success).toBe(false)
    }
    expect(ratchetSchemas.approve.safeParse({ workspace, taskId: 'abc', by: 'human:x' }).success).toBe(false)
  })

  it('refuse unknown workspaces and extra keys', () => {
    expect(ratchetSchemas.status.safeParse({ workspace: '../etc' }).success).toBe(false)
    expect(ratchetSchemas.status.safeParse({ workspace, token: 'x' }).success).toBe(false)
  })
})

describe('REST mapping', () => {
  it('encodes path segments and fills defaults', () => {
    expect(ratchetRequests.room(ratchetSchemas.room.parse({ workspace, id: 'a/b c' }))).toEqual({
      method: 'GET',
      path: '/v1/rooms/a%2Fb%20c',
    })
    expect(ratchetRequests.startContinue(ratchetSchemas.startContinue.parse({ workspace }))).toEqual({
      method: 'POST',
      path: '/v1/operations/continue',
      body: { task_id: null, settle_interrupted: false },
    })
    expect(
      ratchetRequests.startAsk(ratchetSchemas.startAsk.parse({ workspace, agent: 'gpt', prompt: 'hi' })),
    ).toMatchObject({ body: { role: 'researcher', model: null } })
  })
})
