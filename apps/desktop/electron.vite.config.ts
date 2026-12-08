import { resolve } from 'node:path'

import tailwindcss from '@tailwindcss/vite'
import { tanstackRouter } from '@tanstack/router-plugin/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'electron-vite'

export default defineConfig({
  main: {
    // Only signed release builds check for updates (src/main/updater.ts).
    define: { __RATCHET_SIGNED_BUILD__: JSON.stringify(process.env.RATCHET_SIGNED_BUILD === '1') },
  },
  // Sandboxed preloads cannot load node_modules: bundle everything.
  preload: { build: { externalizeDeps: false } },
  renderer: {
    resolve: { alias: { '@': resolve('src/renderer/src') } },
    plugins: [
      tanstackRouter({
        target: 'react',
        autoCodeSplitting: true,
        routesDirectory: resolve('src/renderer/src/routes'),
        generatedRouteTree: resolve('src/renderer/src/routeTree.gen.ts'),
      }),
      react(),
      tailwindcss(),
    ],
  },
})
