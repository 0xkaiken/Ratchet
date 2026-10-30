// The security baseline (plan §6) is non-negotiable: pin it.

import { describe, expect, it, vi } from 'vitest'

vi.mock('electron', () => ({ app: {}, session: {}, shell: {} }))

const { CSP, isAllowedExternal, isAppUrl } = await import('./security')

describe('security baseline', () => {
  it('gives the renderer no network and no inline code', () => {
    expect(CSP).toContain("default-src 'self'")
    expect(CSP).toContain("script-src 'self'")
    expect(CSP).toContain("connect-src 'self'")
    expect(CSP).not.toContain('unsafe-inline')
    expect(CSP).not.toContain('unsafe-eval')
    expect(CSP).not.toMatch(/https?:|ws:/)
  })

  it('navigates only within the app', () => {
    expect(isAppUrl('app://relay/w/abc', undefined)).toBe(true)
    expect(isAppUrl('https://example.com/', undefined)).toBe(false)
    expect(isAppUrl('http://localhost:5173/', undefined)).toBe(false)
    expect(isAppUrl('http://localhost:5173/x', 'http://localhost:5173')).toBe(true)
    expect(isAppUrl('not a url', undefined)).toBe(false)
  })

  it('opens only allow-listed external links', () => {
    expect(isAllowedExternal('https://github.com/utkuvibing/relay-rewrite')).toBe(true)
    expect(isAllowedExternal('https://github.com/someone-else/x')).toBe(false)
    expect(isAllowedExternal('file:///etc/passwd')).toBe(false)
  })
})
