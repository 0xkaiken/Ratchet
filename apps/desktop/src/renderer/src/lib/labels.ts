// Readable labels for the ledger's own words (design §1.2). The literal
// word stays on the element (`data-state`, `title`), so nothing is lost:
// the label is what people read, the literal is what the CLI prints.

const STATE: Record<string, string> = {
  created: 'Created',
  context_ready: 'Context ready',
  plan_ready: 'Plan ready',
  implementing: 'Implementing',
  implemented: 'Implemented',
  verifying: 'Verifying',
  reviewing: 'Reviewing',
  approval_required: 'Needs approval',
  done: 'Done',
  needs_human: 'Needs you',
  'not configured': 'Not configured',
  'runner-owned auth': 'Signs in itself',
  'harness-owned auth': 'Signs in itself',
}

/** The short names under the task rail's nine steps. */
export const RAIL_LABEL: Record<string, string> = {
  created: 'Created',
  context_ready: 'Context',
  plan_ready: 'Plan',
  implementing: 'Implementing',
  implemented: 'Implemented',
  verifying: 'Verifying',
  reviewing: 'Reviewing',
  approval_required: 'Approval',
  done: 'Done',
}

const FEED_KIND: Record<string, string> = {
  clarification_request: 'Question',
  clarification_response: 'Answer',
  decision_request: 'Decision request',
  decision_response: 'Decision reply',
  message_delivered: 'Delivered',
  message_sent: 'Sent',
  room_created: 'Room created',
  room_closed: 'Room closed',
  room_resumed: 'Room resumed',
}

const OPERATION: Record<string, string> = {
  ask: 'Ask',
  build: 'Build',
  continue: 'Continue build',
  discuss: 'Discussion',
  'room-ask': 'Room question',
  'room-decide': 'Room decision',
}

/** `plan_ready` → `Plan ready`: the fallback for words without a label. */
export function humanize(word: string): string {
  const spaced = word.replace(/[_-]+/g, ' ').trim()
  return spaced.charAt(0).toUpperCase() + spaced.slice(1)
}

export const stateLabel = (state: string): string => STATE[state] ?? humanize(state)
export const feedKindLabel = (kind: string): string => FEED_KIND[kind] ?? humanize(kind)
export const operationLabel = (kind: string): string => OPERATION[kind] ?? humanize(kind)
