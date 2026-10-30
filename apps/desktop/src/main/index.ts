// Electron main: window and security policy, the `app://` renderer
// protocol, workspaces (sidecars), IPC and the event bridge to the
// renderer (plan §6 process model).

import { existsSync } from 'node:fs'
import { readFile } from 'node:fs/promises'
import { extname, join, normalize, sep } from 'node:path'

import { BrowserWindow, app, protocol } from 'electron'

import { EVENT_CHANNEL, SIDECAR_CHANNEL } from '../shared/methods'
import { registerIpc } from './ipc'
import { APP_ORIGIN, APP_SCHEME, CSP, installGuards } from './security'
import { SettingsStore } from './settings'
import { startUpdates } from './updater'
import { Workspaces } from './workspaces'

// Tests and development point the app at a scratch profile and binary.
if (process.env.RELAY_DESKTOP_USER_DATA) app.setPath('userData', process.env.RELAY_DESKTOP_USER_DATA)

const devUrl = (!app.isPackaged && process.env.ELECTRON_RENDERER_URL) || undefined
const rendererDir = join(__dirname, '../renderer')

protocol.registerSchemesAsPrivileged([
  { scheme: APP_SCHEME, privileges: { standard: true, secure: true, supportFetchAPI: true } },
])

/** The bundled `relay` binary (plan §6 Packaging), or a development build. */
function relayBinary(): string {
  const exe = process.platform === 'win32' ? 'relay.exe' : 'relay'
  if (process.env.RELAY_BIN) return process.env.RELAY_BIN
  if (app.isPackaged) return join(process.resourcesPath, 'bin', exe)
  return join(app.getAppPath(), '..', '..', 'target', 'debug', exe)
}

const MIME: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.woff2': 'font/woff2',
  '.woff': 'font/woff',
  '.json': 'application/json',
}

/** Serve the built renderer; client-side routes fall back to index.html. */
async function serveRenderer(request: Request): Promise<Response> {
  const pathname = decodeURIComponent(new URL(request.url).pathname)
  let file = normalize(join(rendererDir, pathname))
  if (!file.startsWith(rendererDir + sep) || !extname(file) || !existsSync(file)) {
    file = join(rendererDir, 'index.html')
  }
  const body = await readFile(file)
  return new Response(new Uint8Array(body), {
    headers: {
      'content-type': MIME[extname(file)] ?? 'application/octet-stream',
      'content-security-policy': CSP,
      'x-content-type-options': 'nosniff',
    },
  })
}

function createWindow(): BrowserWindow {
  // The security baseline (plan §6), spelled out where the window is made
  // so static scanners see it; the E2E suite checks the renderer's view.
  const window = new BrowserWindow({
    width: 1280,
    height: 820,
    minWidth: 960,
    minHeight: 640,
    show: false,
    title: 'Relay',
    backgroundColor: '#121314',
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
      nodeIntegrationInWorker: false,
      nodeIntegrationInSubFrames: false,
      webSecurity: true,
      allowRunningInsecureContent: false,
      experimentalFeatures: false,
      webviewTag: false,
      spellcheck: false,
      disableBlinkFeatures: 'Auxclick',
    },
  })
  window.once('ready-to-show', () => window.show())
  void window.loadURL(devUrl ?? `${APP_ORIGIN}/`)
  return window
}

function broadcast(channel: string, payload: unknown): void {
  for (const window of BrowserWindow.getAllWindows()) window.webContents.send(channel, payload)
}

if (!app.requestSingleInstanceLock()) {
  app.quit()
} else {
  const workspaces = new Workspaces(relayBinary())
  workspaces.on('event', (workspace, event) => broadcast(EVENT_CHANNEL, { workspace, event }))
  workspaces.on('state', (workspace, state) => broadcast(SIDECAR_CHANNEL, { workspace, state }))

  if (process.env.RELAY_DESKTOP_TEST === '1') {
    Object.assign(globalThis, {
      __relayTest: {
        sidecarPids: () => workspaces.pids(),
      },
    })
  }

  app.on('second-instance', () => {
    const [window] = BrowserWindow.getAllWindows()
    if (window) {
      if (window.isMinimized()) window.restore()
      window.focus()
    }
  })

  void app.whenReady().then(async () => {
    installGuards(devUrl)
    protocol.handle(APP_SCHEME, serveRenderer)
    const settings = new SettingsStore(app.getPath('userData'))
    registerIpc(workspaces, settings, devUrl)
    createWindow()
    startUpdates()
    const initial = process.env.RELAY_DESKTOP_OPEN
    if (initial) {
      try {
        await workspaces.open(initial)
        settings.remember(initial)
      } catch (err) {
        console.error(`cannot open ${initial}: ${(err as Error).message}`)
      }
    }
  })

  // Stop every sidecar (stdin EOF) before quitting.
  let quitting = false
  app.on('before-quit', (event) => {
    if (quitting) return
    event.preventDefault()
    quitting = true
    void workspaces.closeAll().finally(() => app.quit())
  })

  app.on('window-all-closed', () => {
    if (process.platform !== 'darwin') app.quit()
  })
}
