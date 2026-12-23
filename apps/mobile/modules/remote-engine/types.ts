// The engine's JSON (docs/APP_API.md), as the phone app sees it.

export type Os = 'macos' | 'windows' | 'linux' | 'web' | 'other'
export type Quality = 'speed' | 'balanced' | 'quality'
export type PathKind = 'relay' | 'lan' | 'tailscale' | 'direct'
export type AuthMode = 'one-time-password' | 'permanent-password' | 'approved'
export type Permissions = { control: boolean; clipboard: boolean; files: boolean; audio: boolean }
export type KeyboardLayout = 'us' | 'qwertz' | 'azerty'

export type DisplayInfo = {
  id: number
  name: string
  width: number
  height: number
  scale: number
  x: number
  y: number
  primary: boolean
}

export type DirEntry = { name: string; isDir: boolean; size: number; modified: number }

export type FileTransfer = {
  id: number
  name: string
  size: number
  transferred: number
  direction: 'upload' | 'download'
  status: 'waiting' | 'active' | 'done' | 'failed' | 'cancelled'
  path?: string
  error?: string
}

/** `switching` comes from engines after 2.0.3: someone logs in or out there. */
export type SessionStatus =
  | 'connecting'
  | 'handshaking'
  | 'awaiting-approval'
  | 'awaiting-code'
  | 'connected'
  | 'reconnecting'
  | 'restarting'
  | 'switching'
  | 'closed'

export type CloseCode =
  | 'offline'
  | 'wrong-password'
  | 'locked-out'
  | 'denied'
  | 'password-required'
  | 'host-key-changed'
  | 'timeout'
  | 'version'
  | 'network'
  | 'peer-left'
  | 'closed-by-host'
  | 'closed-by-me'

/** What a computer offers beyond 2.0. */
export type Feature = 'restart' | 'lock' | 'autostart' | 'wake-info' | 'login-screen'

export type HostInfo = {
  name: string
  os: Os
  hostname: string
  displays: DisplayInfo[]
  activeDisplay: number
  permissions: Permissions
  authMode: AuthMode
  fingerprint: string
  features: (Feature | (string & {}))[]
}

export type SessionEvent =
  | { type: 'status'; status: SessionStatus; sas?: string; reason?: string; code?: CloseCode }
  | ({ type: 'host' } & HostInfo)
  | { type: 'video-config'; display: number; width: number; height: number; codec: 'h264' }
  | { type: 'audio-config'; sampleRate: number; channels: number; codec: 'opus' }
  | { type: 'stats'; fps: number; kbps: number; rttMs: number; path: PathKind; encoder: string }
  | { type: 'permissions'; permissions: Permissions }
  | { type: 'chat'; from: 'me' | 'peer'; text: string; ts: number }
  | { type: 'clipboard'; direction: 'sent' | 'received'; kind: 'text' | 'image' }
  | { type: 'file'; transfer: FileTransfer }
  | { type: 'dir-listing'; req: number; path: string; entries: DirEntry[]; error: string | null }
  | { type: 'error'; message: string }
  | { type: 'action'; action: 'restart' | 'lock'; error: string | null }
  | { type: 'wake-info'; macs: string[] }
  | {
      type: 'recording'
      active: boolean
      path: string | null
      startedAt: number
      durationMs: number
      bytes: number
      error: string | null
    }

export type SessionCommand =
  | { t: 'select-display'; id: number }
  | { t: 'quality'; quality: Quality; maxFps: number }
  | { t: 'keyframe' }
  | { t: 'audio'; enabled: boolean }
  | { t: 'clipboard-sync'; enabled: boolean }
  | { t: 'chat'; text: string }
  | { t: 'list-dir'; req: number; path: string }
  | { t: 'fetch-file'; path: string; saveDir?: string }
  | { t: 'send-files'; paths: string[]; destDir?: string }
  | { t: 'cancel-file'; id: number }
  | { t: 'restart' }
  | { t: 'lock-screen' }
  | { t: 'lock-on-disconnect'; enabled: boolean }
  | { t: 'second-factor'; code: string; trust: boolean }
  | { t: 'record'; enabled: boolean; dir?: string }

export type ConnectOptions = {
  deviceId: string
  /** Without one the person at the computer has to allow the session. */
  password?: string
  relayUrl?: string
  name?: string
  quality?: Quality
  /** 0 = up to the computer's display. */
  maxFps?: number
  direct?: boolean
  clipboardSync?: boolean
  reconnect?: boolean
  /** Folder for received files, a file:// URI or a path. */
  downloadsDir?: string
  keyboardLayout?: KeyboardLayout
}

export type Presence = Record<string, { online: boolean; lastSeen: number | null }>
export type RelayCheck = { ok: boolean; latencyMs?: number; version?: string; error?: string }

/** Bits of `modifiers`. */
export const Mod = { ctrl: 1, alt: 2, shift: 4, meta: 8 } as const

/** touch: the finger is the pointer. trackpad: the phone is a trackpad and moves the pointer. */
export type PointerMode = 'touch' | 'trackpad'
