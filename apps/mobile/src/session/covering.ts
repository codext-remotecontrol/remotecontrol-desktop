import type { CloseCode } from '@/engine/types'

import type { SessionState } from './state'

export type Overlay =
  | { kind: 'none' }
  /** The last picture stays, only a small pill tells what is going on. */
  | { kind: 'pill'; reason: 'reconnecting' | 'switching' }
  | { kind: 'connecting' }
  | { kind: 'approval'; sas: string }
  | { kind: 'code'; wrong: boolean; prompt: number }
  | { kind: 'password'; wrong: boolean }
  | { kind: 'restarting' }
  | { kind: 'changed-key' }
  | { kind: 'closed'; code: CloseCode | 'busy'; canRetry: boolean }

const FINAL: CloseCode[] = ['locked-out', 'version']

type Input = Pick<SessionState, 'status' | 'code' | 'reason' | 'sas' | 'codePrompts'> & {
  hasPicture: boolean
  seen: boolean
}

/** What covers the picture in a state of the session. */
export function overlayFor(s: Input): Overlay {
  switch (s.status) {
    case 'connected':
      if (s.hasPicture) return { kind: 'none' }
      return s.seen ? { kind: 'pill', reason: 'reconnecting' } : { kind: 'connecting' }
    case 'connecting':
    case 'handshaking':
    case 'reconnecting':
      return s.seen ? { kind: 'pill', reason: 'reconnecting' } : { kind: 'connecting' }
    case 'switching':
      return s.seen ? { kind: 'pill', reason: 'switching' } : { kind: 'connecting' }
    case 'restarting':
      return { kind: 'restarting' }
    case 'awaiting-approval':
      return { kind: 'approval', sas: s.sas ?? '' }
    case 'awaiting-code':
      return { kind: 'code', wrong: s.reason === 'wrong-code', prompt: s.codePrompts }
    case 'closed': {
      const code = s.code ?? 'network'
      if (code === 'wrong-password' || code === 'password-required') {
        return { kind: 'password', wrong: code === 'wrong-password' }
      }
      if (code === 'host-key-changed') return { kind: 'changed-key' }
      // The relay's limit; the engine has no code of its own for it.
      if (s.reason?.startsWith('too many connection attempts')) return { kind: 'closed', code: 'busy', canRetry: true }
      return { kind: 'closed', code, canRetry: !FINAL.includes(code) }
    }
  }
}

/** Closed while the app was in the background: worth another try without asking. */
export function reconnectsOnReturn(s: Pick<SessionState, 'status' | 'code' | 'everConnected'>): boolean {
  return s.status === 'closed' && s.everConnected && (s.code === 'network' || s.code === 'timeout')
}
