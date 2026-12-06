import { FileText } from 'lucide-react'

import { Empty, Id, Text } from '@/components/common'
import { humanize } from '@/lib/labels'
import type { Artifact } from '@/lib/types'
import { cn } from '@/lib/utils'

/** An artifact's stored content; diffs are colored by line. */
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
    <div className="min-w-0 overflow-hidden rounded-lg border border-border">
      <div className="flex items-center gap-2.5 border-b border-border bg-subtle px-3.5 py-2">
        <span className="font-medium" title={artifact.kind}>
          {humanize(artifact.kind)}
        </span>
        <Id id={artifact.id} />
      </div>
      <div className="max-h-[60vh] overflow-auto p-3.5">
        {isDiff ? (
          <pre className="font-mono text-[12px] leading-relaxed">
            {content.split('\n').map((line, index) => (
              <div
                key={index}
                className={cn(
                  '-mx-3.5 px-3.5',
                  line.startsWith('+') && !line.startsWith('+++') && 'bg-done/10 text-done',
                  line.startsWith('-') && !line.startsWith('---') && 'bg-failed/10 text-failed',
                  line.startsWith('@@') && 'text-progress',
                )}
              >
                {line || ' '}
              </div>
            ))}
          </pre>
        ) : (
          <Text className="font-mono text-[12px] leading-relaxed">{content}</Text>
        )}
      </div>
    </div>
  )
}
