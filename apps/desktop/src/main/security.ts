// The security baseline (plan §6, non-negotiable): every window is
// isolated and sandboxed (its webPreferences are in index.ts), loads only
// the bundled app or the dev server, navigates nowhere else, opens no
// windows, grants no permissions, and runs under a strict CSP.
// `security.test.ts` and the E2E suite pin these.

import { app, session, shell } from 'electron'

export const APP_SCHEME = 'app'
export const APP_ORIGIN = `${APP_SCHEME}://ratchet`

/**
 * The production CSP; the renderer has no network access at all. Inline
 * `<style>` is refused too, so no dependency may inject style elements
 * (React `style` props go through the CSSOM and are unaffected).
 */
export const CSP = [
  "default-src 'self'",
  "script-src 'self'",
  "connect-src 'self'",
  "style-src 'self'",
  "img-src 'self' data:",
  "font-src 'self'",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
  "frame-ancestors 'none'",
].join('; ')

/** Development only: Vite's HMR client needs its own origin and inline preamble. */
export function devCsp(devUrl: string): string {
  const origin = new URL(devUrl).origin
  const socket = origin.replace(/^http/, 'ws')
  return [
    `default-src 'self' ${origin}`,
    `script-src 'self' 'unsafe-inline' ${origin}`,
    `connect-src 'self' ${origin} ${socket}`,
    `style-src 'self' 'unsafe-inline' ${origin}`,
    `img-src 'self' data: ${origin}`,
    `font-src 'self' ${origin}`,
    "object-src 'none'",
    "base-uri 'none'",
  ].join('; ')
}

/** External links the app may hand to the OS browser. */
const EXTERNAL_ALLOW = [/^https:\/\/github\.com\/0xkaiken\//]

export function isAllowedExternal(url: string): boolean {
  return EXTERNAL_ALLOW.some((pattern) => pattern.test(url))
}

export function isAppUrl(url: string, devUrl: string | undefined): boolean {
  try {
    const parsed = new URL(url)
    // Node gives non-special schemes an opaque origin ("null"): compare parts.
    if (parsed.protocol === `${APP_SCHEME}:` && parsed.host === 'ratchet') return true
    return devUrl !== undefined && parsed.origin === new URL(devUrl).origin
  } catch {
    return false
  }
}

/** Install the process-wide guards. Call once, after `app` is ready. */
export function installGuards(devUrl: string | undefined): void {
  session.defaultSession.setPermissionRequestHandler((_contents, _permission, callback) => callback(false))
  session.defaultSession.setPermissionCheckHandler(() => false)
  if (devUrl) {
    const csp = devCsp(devUrl)
    session.defaultSession.webRequest.onHeadersReceived((details, callback) => {
      callback({
        responseHeaders: { ...details.responseHeaders, 'Content-Security-Policy': [csp] },
      })
    })
  }
  app.on('web-contents-created', (_event, contents) => {
    contents.on('will-navigate', (event, url) => {
      if (!isAppUrl(url, devUrl)) event.preventDefault()
    })
    contents.on('will-redirect', (event, url) => {
      if (!isAppUrl(url, devUrl)) event.preventDefault()
    })
    contents.on('will-attach-webview', (event) => event.preventDefault())
    contents.setWindowOpenHandler(({ url }) => {
      if (isAllowedExternal(url)) void shell.openExternal(url)
      return { action: 'deny' }
    })
  })
}
