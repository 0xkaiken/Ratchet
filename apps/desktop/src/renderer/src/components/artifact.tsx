import { Empty, Id, Text } from '@/components/common'
import type { Artifact } from '@/lib/types'
import { cn } from '@/lib/utils'

/** An artifact's stored content; diffs are colored by line. */
export function ArtifactBody({ artifact }: { artifact: Artifact | null }) {
  if (!artifact) return <Empty>Pick an artifact.</Empty>
  const content = artifact.content ?? (artifact.content_ref ? `(stored at ${artifact.content_ref})` : '(empty)')
  const isDiff = artifact.kind.includes('diff')
  return (
    <div className="min-w-0 overflow-auto rounded-md border border-border bg-surface p-3">
      <p className="mb-2 text-muted">
        {artifact.kind} · <Id id={artifact.id} />
      </p>
      {isDiff ? (
        <pre className="font-mono text-[12px]">
          {content.split('\n').map((line, index) => (
            <div
              key={index}
              className={cn(
                line.startsWith('+') && !line.startsWith('+++') && 'text-done',
                line.startsWith('-') && !line.startsWith('---') && 'text-failed',
                line.startsWith('@@') && 'text-progress',
              )}
            >
              {line || ' '}
            </div>
          ))}
        </pre>
      ) : (
        <Text className="font-mono text-[12px]">{content}</Text>
      )}
    </div>
  )
}
