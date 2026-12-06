// The four ways to start work, in one place: the sidebar's New menu and
// the Overview both open the same dialogs through this context.

import { Hammer, type LucideIcon, MessageCircleQuestion, MessagesSquare, Users } from 'lucide-react'
import { createContext, useContext } from 'react'

export type StartKind = 'ask' | 'build' | 'room' | 'discuss'

export const START: { kind: StartKind; title: string; hint: string; icon: LucideIcon }[] = [
  { kind: 'build', title: 'Build', hint: 'Plan, implement, verify and review a change.', icon: Hammer },
  { kind: 'ask', title: 'Ask an agent', hint: 'One question to one agent, one answer back.', icon: MessageCircleQuestion },
  { kind: 'room', title: 'New Room', hint: 'A lasting space where each role has a seat.', icon: Users },
  { kind: 'discuss', title: 'Start a discussion', hint: 'A bounded debate between agents on one topic.', icon: MessagesSquare },
]

export const StartContext = createContext<{
  /** `prompt` prefills the Build dialog (a Room hands its text over). */
  start: (kind: StartKind, prompt?: string) => void
  ready: boolean
}>({
  start: () => undefined,
  ready: false,
})

export const useStart = () => useContext(StartContext)
