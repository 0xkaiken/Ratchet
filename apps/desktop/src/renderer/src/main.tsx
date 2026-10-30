import '@fontsource/inter/400.css'
import '@fontsource/inter/500.css'
import '@fontsource/inter/600.css'
import '@fontsource/jetbrains-mono/400.css'
import './styles.css'

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { RouterProvider, createRouter } from '@tanstack/react-router'
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'

import { routeTree } from './routeTree.gen'

const queryClient = new QueryClient({
  defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } },
})

const router = createRouter({ routeTree, context: { queryClient } })

declare module '@tanstack/react-router' {
  interface Register {
    router: typeof router
  }
}

// Follow the OS theme until Settings say otherwise (design §5).
const dark = window.matchMedia('(prefers-color-scheme: dark)')
const applyTheme = (): void => {
  void window.relay.getSettings().then((result) => {
    const theme = result.ok ? result.data.theme : 'system'
    const isDark = theme === 'dark' || (theme === 'system' && dark.matches)
    document.documentElement.classList.toggle('dark', isDark)
  })
}
dark.addEventListener('change', applyTheme)
applyTheme()

const root = document.getElementById('root')
if (root) {
  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={queryClient}>
        <RouterProvider router={router} />
      </QueryClientProvider>
    </StrictMode>,
  )
}
