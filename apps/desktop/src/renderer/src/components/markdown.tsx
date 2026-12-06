// What an agent wrote, rendered as Markdown (GitHub flavor). Raw HTML in
// the text is shown as text, never rendered. Links and images do not load
// anything: the renderer has no network access (CSP), so a link shows where
// it points and an image shows its description.

import ReactMarkdown from 'react-markdown'
import remarkGfm from 'remark-gfm'

import { cn } from '@/lib/utils'

export function Markdown({ children, className }: { children: string; className?: string }) {
  return (
    <div className={cn('markdown min-w-0 break-words', className)}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={{
          a: ({ href, children: label }) => (
            <span className="underline decoration-border-strong underline-offset-2" title={href}>
              {label}
            </span>
          ),
          img: ({ alt, src }) => (
            <span className="text-muted" title={typeof src === 'string' ? src : undefined}>
              [{alt || 'image'}]
            </span>
          ),
          table: ({ children: rows }) => (
            <div className="overflow-x-auto">
              <table>{rows}</table>
            </div>
          ),
        }}
      >
        {children}
      </ReactMarkdown>
    </div>
  )
}
