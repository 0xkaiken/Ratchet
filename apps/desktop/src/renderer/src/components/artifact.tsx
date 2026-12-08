import { FileText } from 'lucide-react'

import { Empty, Id, Text } from '@/components/common'
import { humanize } from '@/lib/labels'
import type { Artifact } from '@/lib/types'
import { cn } from '@/lib/utils'

/** An artifact's stored content inside a sharp recessed terminal/diff viewport. */
export function ArtifactBody({ artifact }: { artifact: Artifact | null }) {
  if (!artifact) {
    return (
      <Empty icon={FileText} title="Pick an artifact">
        Its stored content shows here, exactly as the ledger holds it.
      </Empty>
    )
  }
  const content = artifact.content ?? (artifact.content_ref ? `(stored at ${artifact.content_ref})` : '(empty)')
  const isDiff = artifact.kind.includes('diff')
  return (
    <div className="min-w-0 overflow-hidden rounded-[6px] border border-border-strong bg-well">
      <div className="flex items-center gap-2.5 border-b border-border bg-elevated/60 px-4 py-2">
        <span className="font-medium text-foreground" title={artifact.kind}>
          {humanize(artifact.kind)}
        </span>
        <Id id={artifact.id} />
      </div>
      <div className="max-h-[60vh] overflow-auto p-4">
        {isDiff ? (
          <pre className="font-mono text-[12px] leading-relaxed">
            {content.split('\n').map((line, index) => (
              <div
                key={index}
                className={cn(
                  '-mx-4 px-4',
                  line.startsWith('+') && !line.startsWith('+++') && 'bg-done/[0.11] text-done',
                  line.startsWith('-') && !line.startsWith('---') && 'bg-failed/[0.11] text-failed',
                  line.startsWith('@@') && 'bg-progress/[0.08] text-progress',
                )}
              >
                {line || ' '}
              </div>
            ))}
          </pre>
        ) : (
          <Text className="font-mono text-[12px] leading-relaxed text-foreground/92">{content}</Text>
        )}
      </div>
    </div>
  )
}
