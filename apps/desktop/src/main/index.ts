// Electron main: window and security policy, the `app://` renderer
// protocol, workspaces (sidecars), IPC and the event bridge to the
// renderer (plan §6 process model).

import { existsSync } from 'node:fs'
import { readFile } from 'node:fs/promises'
import { extname, join, normalize, sep } from 'node:path'

import { BrowserWindow, app, nativeTheme, protocol } from 'electron'

import { EVENT_CHANNEL, SIDECAR_CHANNEL } from '../shared/methods'
import { registerIpc } from './ipc'
import { APP_ORIGIN, APP_SCHEME, CSP, installGuards } from './security'
import { SettingsStore } from './settings'
import { startUpdates } from './updater'
import { Workspaces } from './workspaces'

// Tests and development point the app at a scratch profile and binary.
if (process.env.RATCHET_DESKTOP_USER_DATA) app.setPath('userData', process.env.RATCHET_DESKTOP_USER_DATA)

const devUrl = (!app.isPackaged && process.env.ELECTRON_RENDERER_URL) || undefined
const rendererDir = join(__dirname, '../renderer')

protocol.registerSchemesAsPrivileged([
  { scheme: APP_SCHEME, privileges: { standard: true, secure: true, supportFetchAPI: true } },
])

/** The bundled `ratchet` binary (plan §6 Packaging), or a development build. */
function ratchetBinary(): string {
  const exe = process.platform === 'win32' ? 'ratchet.exe' : 'ratchet'
  if (process.env.RATCHET_BIN) return process.env.RATCHET_BIN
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
  // The build references assets relative to the page (`./assets/…`), so
  // after a reload on a nested route they are asked for under that route.
  const assets = pathname.lastIndexOf('/assets/')
  let file = normalize(join(rendererDir, assets > 0 ? pathname.slice(assets) : pathname))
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

/** The window chrome colors: top-right stage bar (`--surface`) and `--foreground`. */
const CHROME = {
  light: { color: '#f8f9fc', symbolColor: '#10131c' },
  dark: { color: '#07090e', symbolColor: '#eceef5' },
} as const
const TITLE_BAR_HEIGHT = 40
/** Windows draws its caption buttons over the app's own title bar. */
const overlaysTitleBar = process.platform === 'win32'
const chrome = () => (nativeTheme.shouldUseDarkColors ? CHROME.dark : CHROME.light)

/** Keep the caption buttons and window background in step with the theme. */
function applyChrome(): void {
  for (const window of BrowserWindow.getAllWindows()) {
    window.setBackgroundColor(chrome().color)
    if (overlaysTitleBar) window.setTitleBarOverlay({ ...chrome(), height: TITLE_BAR_HEIGHT })
  }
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
    title: 'Ratchet',
    backgroundColor: chrome().color,
    ...(overlaysTitleBar
      ? { titleBarStyle: 'hidden' as const, titleBarOverlay: { ...chrome(), height: TITLE_BAR_HEIGHT } }
      : {}),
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
  const settings = new SettingsStore(app.getPath('userData'))
  const workspaces = new Workspaces(ratchetBinary(), settings.file)
  workspaces.on('event', (workspace, event) => broadcast(EVENT_CHANNEL, { workspace, event }))
  workspaces.on('state', (workspace, state) => broadcast(SIDECAR_CHANNEL, { workspace, state }))

  if (process.env.RATCHET_DESKTOP_TEST === '1') {
    Object.assign(globalThis, {
      __ratchetTest: {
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
    // The saved theme drives `prefers-color-scheme` and the window chrome.
    nativeTheme.themeSource = settings.get().theme
    settings.onChange = (next) => {
      nativeTheme.themeSource = next.theme
    }
    nativeTheme.on('updated', applyChrome)
    registerIpc(workspaces, settings, devUrl)
    createWindow()
    startUpdates()
    const initial = process.env.RATCHET_DESKTOP_OPEN
    if (initial) {
      try {
        settings.remember((await workspaces.open(initial)).path)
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
