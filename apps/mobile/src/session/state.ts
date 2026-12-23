import type {
  CloseCode,
  FileTransfer,
  HostInfo,
  PathKind,
  Permissions,
  SessionEvent,
  SessionStatus,
} from '@/engine/types'

export type ChatMessage = { from: 'me' | 'peer'; text: string; ts: number }
export type Stats = { fps: number; rttMs: number; path: PathKind }
export type Listing = Extract<SessionEvent, { type: 'dir-listing' }>
export type Recording = { startedAt: number; path: string | null }

export type SessionState = {
  status: SessionStatus
  code: CloseCode | null
  reason: string | null
  sas: string | null
  /** Goes up every time the computer asks for the authenticator code. */
  codePrompts: number
  everConnected: boolean
  host: HostInfo | null
  permissions: Permissions | null
  display: number | null
  /** Width divided by height of the picture. */
  aspect: number | null
  stats: Stats | null
  chat: ChatMessage[]
  unread: number
  transfers: FileTransfer[]
  listing: Listing | null
  recording: Recording | null
}

export const INITIAL: SessionState = {
  status: 'connecting',
  code: null,
  reason: null,
  sas: null,
  codePrompts: 0,
  everConnected: false,
  host: null,
  permissions: null,
  display: null,
  aspect: null,
  stats: null,
  chat: [],
  unread: 0,
  transfers: [],
  listing: null,
  recording: null,
}

function upsert(transfers: FileTransfer[], next: FileTransfer): FileTransfer[] {
  const known = transfers.find((t) => t.id === next.id)
  if (!known) return [next, ...transfers]
  // A refused transfer comes back without its name and size.
  const merged = { ...next, name: next.name || known.name, size: next.size || known.size }
  return transfers.map((t) => (t === known ? merged : t))
}

export function reduceSession(state: SessionState, event: SessionEvent): SessionState {
  switch (event.type) {
    case 'status':
      return {
        ...state,
        status: event.status,
        code: event.status === 'closed' ? (event.code ?? 'network') : null,
        reason: event.reason ?? null,
        sas: event.sas ?? null,
        codePrompts: state.codePrompts + (event.status === 'awaiting-code' ? 1 : 0),
        everConnected: state.everConnected || event.status === 'connected',
        stats: event.status === 'connected' ? state.stats : null,
      }
    case 'host': {
      const { type: _, ...host } = event
      return { ...state, host, permissions: host.permissions, display: state.display ?? host.activeDisplay }
    }
    case 'video-config':
      return { ...state, display: event.display, aspect: event.width / event.height }
    case 'permissions':
      return { ...state, permissions: event.permissions }
    case 'stats':
      return { ...state, stats: { fps: event.fps, rttMs: event.rttMs, path: event.path } }
    case 'chat': {
      const message = { from: event.from, text: event.text, ts: event.ts }
      return { ...state, chat: [...state.chat, message], unread: state.unread + (event.from === 'peer' ? 1 : 0) }
    }
    case 'file':
      return { ...state, transfers: upsert(state.transfers, event.transfer) }
    case 'dir-listing':
      return { ...state, listing: event }
    case 'recording':
      return { ...state, recording: event.active ? { startedAt: event.startedAt, path: event.path } : null }
    default:
      return state
  }
}
