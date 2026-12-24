import { create } from 'zustand'

import type { PointerMode, Quality } from '@/engine'
import { formatId } from '@/lib/id'
import { useComputers } from '@/state/computers'

import { INITIAL, type SessionState } from './state'

export type Session = SessionState & {
  deviceId: string | null
  /** The computer's own relay, null for the one in Settings. */
  relay: string | null
  /** Handle of the engine; null while no connection was started. */
  handle: string | null
  /** The picture of this connection is on the screen. */
  hasPicture: boolean
  /** The person has seen this computer since the session was opened, also before a reconnect. */
  seen: boolean
  pointerMode: PointerMode
  quality: Quality
  sound: boolean
  /** Only a part of the computer's screen is in sight. */
  zoomed: boolean
  /** Counts up to ask the screen for the whole picture again. */
  zoomResets: number
}

export const IDLE: Session = {
  ...INITIAL,
  deviceId: null,
  relay: null,
  handle: null,
  hasPicture: false,
  seen: false,
  pointerMode: 'trackpad',
  quality: 'balanced',
  sound: false,
  zoomed: false,
  zoomResets: 0,
}

export const useSession = create<Session>(() => IDLE)

export const useSessionComputer = () => {
  const id = useSession((s) => s.deviceId)
  return useComputers((s) => s.computers.find((c) => c.id === id))
}

/** What the person calls this computer, or its ID before the first connection. */
export function useSessionName(): string {
  const computer = useSessionComputer()
  const hostName = useSession((s) => s.host?.name)
  const id = useSession((s) => s.deviceId)
  return computer?.name ?? hostName ?? formatId(id ?? '')
}
