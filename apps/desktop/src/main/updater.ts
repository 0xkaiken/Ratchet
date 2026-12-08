// Auto-update (plan §6): electron-updater against GitHub Releases, signed
// feeds only. Only a signed release build (RATCHET_SIGNED_BUILD=1 at build
// time) checks for updates; development and unsigned builds never do.

import { app } from 'electron'
import { autoUpdater } from 'electron-updater'

declare const __RATCHET_SIGNED_BUILD__: boolean

export function startUpdates(): void {
  if (!app.isPackaged || !__RATCHET_SIGNED_BUILD__) return
  autoUpdater.autoDownload = true
  autoUpdater.autoInstallOnAppQuit = true
  autoUpdater.on('error', (err) => console.error(`update check failed: ${err.message}`))
  void autoUpdater.checkForUpdatesAndNotify().catch(() => undefined)
}
