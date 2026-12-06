import { create } from 'zustand'
import type {
  ChatMessage,
  CloseCode,
  DirEntry,
  FileTransfer,
  HostEvent,
  Os,
  Permissions,
  Quality,
  RecordingEvent,
  SessionEvent,
  SessionSnapshot,
  SessionStatus,
  StatsEvent,
  VideoConfigEvent,
} from '@/lib/types'
import type { CursorShape } from '@/lib/input/cursor'
import type { ScaleMode } from '@/lib/input/coords'
import type { PipelineStats } from '@/lib/video/pipeline'
import type { AudioPlayerState } from '@/lib/audio/player'

export type Panel = 'files' | 'chat' | null

export type DirListing = { req: number; path: string; entries: DirEntry[]; error: string | null }

export type SessionState = {
  sessionId: string
  deviceId: string
  status: SessionStatus
  sas?: string
  closeCode?: CloseCode
  reason?: string
  host?: HostEvent
  savedName?: string
  savedOs?: Os | null
  video?: VideoConfigEvent
  stats?: StatsEvent
  local?: PipelineStats
  frameSize?: { width: number; height: number }
  timeToPicture?: number
  permissions?: Permissions
  everConnected: boolean
  firstFrame: boolean
  cursorShapes: Record<number, CursorShape>
  cursorId: number | null
  cursorPos: { x: number; y: number; visible: boolean }
  chat: ChatMessage[]
  unread: number
  transfers: Record<number, FileTransfer>
  listing: DirListing | null
  panel: Panel
  scale: ScaleMode
  quality: Quality
  maxFps: number
  viewOnly: boolean
  clipboardSync: boolean
  captured: boolean
  audioConfig?: { sampleRate: number; channels: number }
  audioOn: boolean
  audioState: AudioPlayerState
  /** Lock the remote computer when this side disconnects (kept in localStorage). */
  lockOnDisconnect: boolean
  /** Counts the host's requests for an authenticator code. */
  codePrompts: number
  recording?: RecordingEvent
}

const LOCK_ON_DISCONNECT_KEY = 'rc.lockOnDisconnect'

function storedLockOnDisconnect(): boolean {
  try {
    return localStorage.getItem(LOCK_ON_DISCONNECT_KEY) === '1'
  } catch {
    return false
  }
}

export function storeLockOnDisconnect(on: boolean) {
  try {
    localStorage.setItem(LOCK_ON_DISCONNECT_KEY, on ? '1' : '0')
  } catch {
    /* storage unavailable */
  }
}

export const useSession = create<SessionState>(() => ({
  sessionId: '',
  deviceId: '',
  status: 'connecting',
  everConnected: false,
  firstFrame: false,
  cursorShapes: {},
  cursorId: null,
  cursorPos: { x: 0.5, y: 0.5, visible: false },
  chat: [],
  unread: 0,
  transfers: {},
  listing: null,
  panel: null,
  scale: 'fit',
  quality: 'balanced',
  maxFps: 60,
  viewOnly: false,
  clipboardSync: true,
  captured: false,
  audioOn: false,
  audioState: 'off',
  lockOnDisconnect: storedLockOnDisconnect(),
  codePrompts: 0,
}))

export function applySnapshot(s: SessionSnapshot) {
  const prev = useSession.getState()
  useSession.setState({
    sessionId: s.sessionId,
    deviceId: s.deviceId,
    status: s.status,
    sas: s.sas,
    closeCode: s.status === 'closed' ? s.code : undefined,
    reason: s.reason,
    host: s.host,
    video: s.video,
    permissions: s.host?.permissions,
    everConnected: prev.everConnected || s.status === 'connected',
  })
}

export function applyEvent(e: SessionEvent): void {
  const set = useSession.setState
  const get = useSession.getState
  switch (e.type) {
    case 'status':
      set({
        status: e.status,
        sas: e.sas,
        closeCode: e.status === 'closed' ? e.code : undefined,
        reason: e.reason,
        everConnected: get().everConnected || e.status === 'connected',
      })
      if (e.status === 'connecting' || e.status === 'handshaking' || e.status === 'awaiting-approval') {
        set({ firstFrame: false })
      }
      if (e.status === 'awaiting-code') set({ firstFrame: false, codePrompts: get().codePrompts + 1 })
      break
    case 'host':
      set({ host: e, permissions: e.permissions })
      break
    case 'video-config':
      set({ video: e })
      break
    case 'audio-config':
      set({ audioConfig: { sampleRate: e.sampleRate, channels: e.channels } })
      break
    case 'cursor-pos':
      set({ cursorPos: { x: e.x, y: e.y, visible: e.visible } })
      break
    case 'cursor-shape':
      set({ cursorShapes: { ...get().cursorShapes, [e.id]: e }, cursorId: e.id })
      break
    case 'cursor-ref':
      set({ cursorId: e.id })
      break
    case 'stats':
      set({ stats: e })
      break
    case 'permissions':
      set({ permissions: e.permissions })
      break
    case 'chat': {
      const msg: ChatMessage = { from: e.from, text: e.text, ts: e.ts }
      const open = get().panel === 'chat'
      set({ chat: [...get().chat, msg].slice(-500), unread: open || e.from === 'me' ? get().unread : get().unread + 1 })
      break
    }
    case 'file':
      set({ transfers: { ...get().transfers, [e.transfer.id]: e.transfer } })
      break
    case 'dir-listing':
      set({ listing: { req: e.req, path: e.path, entries: e.entries, error: e.error } })
      break
    case 'recording':
      set({ recording: e })
      break
    default:
      break
  }
}
