export type Os = 'macos' | 'windows' | 'linux' | 'web' | 'other'
export type PermissionState = 'granted' | 'denied' | 'unknown' | 'not-needed'
export type Permissions = { control: boolean; clipboard: boolean; files: boolean; audio: boolean }
export type Quality = 'speed' | 'balanced' | 'quality'
export type PathKind = 'relay' | 'lan' | 'tailscale' | 'direct'
export type AuthMode = 'one-time-password' | 'permanent-password' | 'approved'
export type RelayStatus = 'connecting' | 'online' | 'offline' | 'error'
export type PermissionKind = 'screenRecording' | 'accessibility'
/** The list in System Settings that `accessibility` is granted in; Apple renamed it in macOS 27.0 and 27.3. */
export type AccessibilityPane = 'accessibility' | 'deviceControl' | 'protectionOverride'

export type HostSession = {
  sessionId: string
  viewerName: string
  viewerOs: Os
  viewerDeviceId: string | null
  startedAt: number
  authMode: AuthMode
  permissions: Permissions
  path: PathKind
}

export type ViewerSessionInfo = { sessionId: string; deviceId: string; name: string }

/** Whether this computer can be reached at its login screen, before anyone logs in. */
export type LoginScreen = {
  /** foreign: turned on by another user of this computer. */
  state: 'unsupported' | 'off' | 'on' | 'foreign'
  /** Why it is unsupported (English). */
  reason?: string
  notes: ('disk-encryption' | 'wayland-login')[]
  /** What went wrong at the last login screen (English). */
  error?: string
}

export type AppState = {
  deviceId: string
  deviceName: string
  version: string
  os: Os
  relay: { url: string; custom: boolean; status: RelayStatus; error?: string }
  oneTimePassword: string | null
  permanentPasswordSet: boolean
  permissions: {
    screenRecording: PermissionState
    accessibility: PermissionState
    accessibilityPane: AccessibilityPane
  }
  hostSessions: HostSession[]
  viewerSessions: ViewerSessionInfo[]
  /** A host session that just failed, shown by the overlay for a few seconds. */
  hostError?: HostErrorEvent
  /** The permanent password also needs a code from an authenticator app. */
  secondFactor: boolean
  /** Viewer devices that skip the code for now. */
  trustedDevices: number
  loginScreen: LoginScreen
  keepAwake: KeepAwake
}

/** What came of `Settings.keepAwake`. 'lid-sleeps': awake, but closing the lid still puts it to sleep. */
export type KeepAwake = {
  state: 'off' | 'on' | 'low-battery' | 'lid-sleeps' | 'failed'
  hasLid: boolean
  error?: string
}

export type SecondFactorSetup = { secret: string; uri: string; qrSvg: string }

export type AcceptIncoming = 'ask' | 'password-only' | 'off'
export type Theme = 'system' | 'light' | 'dark'
export type Language = 'system' | 'en' | 'de'

export type Settings = {
  deviceName: string
  relayUrl: string | null
  launchAtLogin: boolean
  /** Changing it may ask for the administrator ('cancelled' when the prompt was closed). */
  keepAwake: boolean
  acceptIncoming: AcceptIncoming
  oneTimePassword: boolean
  directConnections: boolean
  defaultQuality: Quality
  maxFps: number
  defaultPermissions: Permissions
  syncClipboard: boolean
  theme: Theme
  language: Language
  autoUpdate: boolean
  /** Lock this computer when the last remote session ends. */
  lockOnSessionEnd: boolean
  /** The permanent password works only from approved devices; others are asked for first. */
  approvedDevicesOnly: boolean
}

export type ApprovedDevice = { fingerprint: string; deviceIds: string[]; name: string; approvedAt: number }

export type SavedDevice = {
  id: string
  name: string
  os: Os | null
  lastConnected: number | null
  hasPassword: boolean
  fingerprint: string | null
  pinned: boolean
  /** Address book group; null = not in a group. */
  group: string | null
  /** MAC addresses for wake-on-LAN ("aa:bb:cc:dd:ee:ff"), learned while connected; empty until then. */
  macs: string[]
}

export type HistoryDirection = 'incoming' | 'outgoing'

/** One session on this computer (incoming) or from it (outgoing), however often it reconnected. */
export type HistoryEntry = {
  id: string
  direction: HistoryDirection
  /** Outgoing: the remote computer. Incoming: the id the viewer claimed, trusted only when knownDevice. */
  deviceId: string | null
  name: string
  os: Os | null
  /** Incoming: this viewer (id + key) was approved on this computer before. */
  knownDevice: boolean
  /** Incoming: the viewer's key. Outgoing: the remote computer's key. */
  fingerprint: string | null
  authMode: AuthMode | null
  startedAt: number
  endedAt: number | null
  /** 'connected', or the close code of an outgoing attempt that never connected; null while connecting. */
  outcome: 'connected' | CloseCode | null
  /** Why it ended: the host's reason (incoming), the close code (outgoing) or 'interrupted'; null while open. */
  endReason: string | null
}

export type Presence = { online: boolean; lastSeen: number | null }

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

export type MouseButtonName = 'left' | 'right' | 'middle' | 'back' | 'forward'

export type InputEvent =
  | { t: 'move'; x: number; y: number }
  | { t: 'button'; button: MouseButtonName; down: boolean }
  | { t: 'wheel'; dx: number; dy: number }
  | { t: 'key'; code: string; down: boolean }
  | { t: 'text'; text: string }
  | { t: 'release-all' }
  | { t: 'secure-attention' }

export type SessionCommand =
  | { t: 'select-display'; id: number }
  | { t: 'quality'; quality: Quality; maxFps: number }
  | { t: 'keyframe' }
  | { t: 'decode-mode'; mode: 'webcodecs' | 'native' }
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
  | { t: 'disconnect' }

export type SessionStatus =
  | 'connecting'
  | 'handshaking'
  | 'awaiting-approval'
  | 'awaiting-code'
  | 'connected'
  | 'reconnecting'
  | 'restarting'
  /** The remote computer moves between its login screen and a desktop; the session reconnects by itself. */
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

export type HostEvent = {
  type: 'host'
  name: string
  os: Os
  hostname: string
  displays: DisplayInfo[]
  activeDisplay: number
  permissions: Permissions
  authMode: AuthMode
  fingerprint: string
  /**
   * Optional host features: 'restart', 'lock', 'autostart', ... (empty for hosts before 2.0.2).
   * 'login-screen': the host shows its login screen and only allows viewing and control.
   */
  features: string[]
}

export type AudioConfigEvent = { type: 'audio-config'; sampleRate: number; channels: number; codec: 'opus' }

export type VideoConfigEvent = {
  type: 'video-config'
  display: number
  width: number
  height: number
  codec: 'h264'
}

export type StatsEvent = {
  type: 'stats'
  fps: number
  kbps: number
  rttMs: number
  path: PathKind
  encoder: string
}

export type ChatMessage = { from: 'me' | 'peer'; text: string; ts: number }

export type RecordingEvent = {
  type: 'recording'
  active: boolean
  /** The file being written; once stopped, the last file written. Null until the first frame was written. */
  path: string | null
  /** When recording was started (unix ms). */
  startedAt: number
  durationMs: number
  bytes: number
  /** Why the recording ended by itself. */
  error: string | null
}

export type SessionEvent =
  | { type: 'status'; status: SessionStatus; sas?: string; reason?: string; code?: CloseCode }
  | HostEvent
  | VideoConfigEvent
  | AudioConfigEvent
  | { type: 'cursor-pos'; x: number; y: number; visible: boolean }
  | { type: 'cursor-shape'; id: number; width: number; height: number; hotX: number; hotY: number; png: string }
  | { type: 'cursor-ref'; id: number }
  | StatsEvent
  | { type: 'permissions'; permissions: Permissions }
  | ({ type: 'chat' } & ChatMessage)
  | { type: 'clipboard'; direction: 'sent' | 'received'; kind: 'text' | 'image' }
  | { type: 'file'; transfer: FileTransfer }
  | { type: 'dir-listing'; req: number; path: string; entries: DirEntry[]; error: string | null }
  | { type: 'error'; message: string }
  | { type: 'action'; action: 'restart' | 'lock'; error: string | null }
  | { type: 'wake-info'; macs: string[] }
  | RecordingEvent

export type SessionSnapshot = {
  sessionId: string
  deviceId: string
  status: SessionStatus
  sas?: string
  code?: CloseCode
  reason?: string
  host?: HostEvent
  video?: VideoConfigEvent
}

export type IncomingRequest = {
  requestId: string
  viewerName: string
  viewerOs: Os
  viewerDeviceId: string | null
  sas: string
  permissions: Permissions
  fingerprint?: string | null
  known?: boolean
}

export type RelayTestResult = { ok: boolean; latencyMs?: number; error?: string }

export type HostChatEvent = { sessionId: string } & ChatMessage
export type HostFileEvent = { sessionId: string; transfer: FileTransfer }
export type HostErrorEvent = { sessionId: string | null; message: string }

export type AppEvents = {
  'app-state': AppState
  'incoming-request': { requestId: string }
  'incoming-cancelled': { requestId: string }
  'host-chat': HostChatEvent
  'host-file': HostFileEvent
  'host-error': HostErrorEvent
  'history-changed': null
}

export type DebugAction = 'incoming' | 'relay-offline' | 'relay-online' | 'permissions-denied' | 'host-session'
