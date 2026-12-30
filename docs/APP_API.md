# Desktop app contract: Rust (src-tauri) <-> UI (React)

The UI talks to Rust only through the commands and events below (`apps/desktop/src/lib/api.ts` wraps them with
types). All names are exact. Tauri commands take camelCase arguments in JS (`invoke('connect', { id, password })`)
and snake_case in Rust.

## Windows (created by Rust)

| Label | Route | What |
|---|---|---|
| `main` | `#/` | Home: this device's id + password, connect box, devices, settings sheet |
| `session-<sessionId>` | `#/session/<sessionId>` | One viewer session (remote screen + toolbar) |
| `incoming-<requestId>` | `#/incoming/<requestId>` | Small always-on-top prompt: approve an incoming session |
| `host-overlay` | `#/host-overlay` | Small always-on-top pill while someone controls this computer |

The tray menu (Rust) shows the id, "Open RemoteControl", "Copy ID", active sessions with "Disconnect", "Quit".
Closing `main` hides it (the app keeps running in the tray to stay reachable); Quit from the tray exits.

## Types (TypeScript)

```ts
type Os = 'macos' | 'windows' | 'linux' | 'web' | 'other'
type PermissionState = 'granted' | 'denied' | 'unknown' | 'not-needed'
type Permissions = { control: boolean; clipboard: boolean; files: boolean; audio: boolean }
type Quality = 'speed' | 'balanced' | 'quality'
type PathKind = 'relay' | 'lan' | 'tailscale' | 'direct'
type AuthMode = 'one-time-password' | 'permanent-password' | 'approved'

type AppState = {
  deviceId: string                 // "123456789"
  deviceName: string
  version: string                  // "2.0.0"
  os: Os
  relay: { url: string; custom: boolean; status: 'connecting' | 'online' | 'offline' | 'error'; error?: string }
  oneTimePassword: string | null   // null when disabled in settings
  permanentPasswordSet: boolean
  permissions: {
    screenRecording: PermissionState
    accessibility: PermissionState
    accessibilityPane: 'accessibility' | 'deviceControl' | 'protectionOverride'  // its name in System Settings: macOS 26, 27.0, 27.3
  }
  hostSessions: HostSession[]      // people connected to THIS computer
  viewerSessions: { sessionId: string; deviceId: string; name: string }[]
  hostError?: { sessionId: string | null; message: string }  // last host-side error (screen can't be shared), shown for ~10 s
  secondFactor: boolean            // the permanent password also needs a code from an authenticator app
  trustedDevices: number           // viewer devices that skip that code for now ("don't ask again for 30 days")
  loginScreen: LoginScreen         // reachable before anyone logs in (docs/SERVICE.md)
  keepAwake: { state: 'off' | 'on' | 'low-battery' | 'lid-sleeps' | 'failed'; hasLid: boolean; error?: string }
}

type LoginScreen = {
  state: 'unsupported' | 'off' | 'on' | 'foreign'   // foreign: turned on by another user of this computer
  reason?: string                                   // why it is unsupported
  notes: ('disk-encryption' | 'wayland-login')[]
  error?: string                                    // what went wrong at the last login screen
}

type HostSession = {
  sessionId: string
  viewerName: string
  viewerOs: Os
  viewerDeviceId: string | null    // claimed by the viewer; unverified unless knownDevice
  viewerFingerprint: string        // the viewer's identity key (it signed the handshake)
  knownDevice: boolean             // this id + key was approved on this computer before
  startedAt: number                // unix ms
  authMode: AuthMode
  permissions: Permissions
  path: PathKind
}

type Settings = {
  deviceName: string
  relayUrl: string | null          // null = default Codext relay
  launchAtLogin: boolean
  keepAwake: boolean                // no sleep, also with the lid closed (docs/KEEP_AWAKE.md)
  acceptIncoming: 'ask' | 'password-only' | 'off'
  oneTimePassword: boolean         // show/enable the one-time password
  directConnections: boolean       // LAN / Tailscale shortcut (default true)
  defaultQuality: Quality
  maxFps: number                   // frame rate to ask hosts for; 0 = up to their display's refresh rate (default)
  defaultPermissions: Permissions  // what a session gets by default
  syncClipboard: boolean           // viewer default
  theme: 'system' | 'light' | 'dark'
  language: 'system' | 'en' | 'de'
  autoUpdate: boolean
  lockOnSessionEnd: boolean        // lock this computer when the last remote session ends (default false)
  approvedDevicesOnly: boolean     // the permanent password only connects unattended from approved devices; a new
                                   // device gets the incoming prompt first (default false)
}

type ApprovedDevice = {
  fingerprint: string              // the viewer's key fingerprint (groups of 4 hex digits)
  deviceIds: string[]              // RemoteControl ids this key connected from
  name: string                     // the name it gave when it was approved
  approvedAt: number | null        // Unix ms; null for devices approved before 2.0.2
}

type SavedDevice = {
  id: string
  name: string                     // user label, defaults to the host's name
  os: Os | null
  lastConnected: number | null
  hasPassword: boolean             // a permanent password is stored in the OS keychain
  fingerprint: string | null       // pinned host key fingerprint
  pinned: boolean
  group: string | null             // address book group, null = none (files without it load as null)
  macs: string[]                   // wake-on-LAN addresses ("aa:bb:cc:dd:ee:ff") the host sent while connected; [] until then
}

// One session on this computer (incoming) or from it (outgoing). Kept in history.json in the app data folder,
// newest first, at most 500 entries. A viewer window is one entry however often it reconnects; a retry after a
// failed attempt reopens it. Each incoming (authenticated) host session is its own entry.
type HistoryEntry = {
  id: string                       // the session id
  direction: 'incoming' | 'outgoing'
  deviceId: string | null          // outgoing: the remote computer; incoming: the id the viewer claimed
  name: string
  os: Os | null
  knownDevice: boolean             // incoming: this id + key was approved before (otherwise deviceId is unverified)
  fingerprint: string | null       // incoming: the viewer's key; outgoing: the remote computer's key
  authMode: AuthMode | null
  startedAt: number                // unix ms
  endedAt: number | null           // null while running or after a crash; quitting the app ends open sessions
  outcome: 'connected' | CloseCode | null  // a CloseCode when an outgoing attempt never connected; null while connecting
  endReason: string | null         // incoming: 'closed-by-viewer' | 'closed-by-host' | 'peer-left' | 'network' |
                                   // 'timeout' | 'error' | 'closed'; outgoing: the CloseCode; both: 'interrupted'
                                   // (the app stopped without ending it); null while running
}

type DisplayInfo = { id: number; name: string; width: number; height: number; scale: number; x: number; y: number; primary: boolean }
type DirEntry = { name: string; isDir: boolean; size: number; modified: number }
type FileTransfer = {
  id: number; name: string; size: number; transferred: number
  direction: 'upload' | 'download'; status: 'waiting' | 'active' | 'done' | 'failed' | 'cancelled'
  path?: string; error?: string
}
```

## Commands

### App and settings
| Command | Args | Returns |
|---|---|---|
| `app_state` | - | `AppState` |
| `get_settings` | - | `Settings` |
| `update_settings` | `{ patch: Partial<Settings> }` | `Settings` |
| `refresh_one_time_password` | - | `string` |
| `set_permanent_password` | `{ password: string \| null }` | - |
| `test_relay` | `{ url: string }` | `{ ok: boolean; latencyMs?: number; error?: string }` |
| `request_permission` | `{ kind: 'screenRecording' \| 'accessibility' }` | - |
| `open_permission_settings` | `{ kind }` | - |
| `copy_text` | `{ text: string }` | - |
| `qr_code` | `{ text: string }` | `string` (SVG document; the "Connect a phone" dialog) |
| `second_factor_setup` | - | `{ secret: string; uri: string; qrSvg: string }` (new secret, not active yet; `secret` is base32 in groups of 4, `uri` is `otpauth://totp/...`) |
| `second_factor_enable` | `{ code: string }` | - (activates the secret from the last setup when the code is right, else `invalid-argument`) |
| `second_factor_disable` | - | - |
| `forget_trusted_devices` | - | - (every device has to enter the code again) |
| `list_approved_devices` | - | `ApprovedDevice[]` (devices approved in the incoming prompt on this computer, newest first) |
| `login_screen_enable` | - | - (administrator prompt; also turns on launch at login; `password-needed` without a permanent password, `cancelled` when the prompt was closed) |
| `login_screen_disable` | - | - (administrator prompt; `cancelled`) |
| `forget_approved_device` | `{ fingerprint: string }` | - (the device asks again next time; `not-found` if unknown) |

`second_factor_*` and the security-related settings are refused (`locked`) while someone is connected to this
computer.

### Address book
| Command | Args | Returns |
|---|---|---|
| `list_devices` | - | `SavedDevice[]` |
| `save_device` | `{ id: string; name?: string; password?: string \| null; pinned?: boolean; group?: string \| null }` | `SavedDevice` (`group`: trimmed, `null` or `""` removes it, at most 40 characters, else `invalid-argument`; absent = unchanged) |
| `remove_device` | `{ id: string }` | - |
| `presence` | `{ ids: string[] }` | `Record<string, { online: boolean; lastSeen: number \| null }>` |
| `wake_device` | `{ id: string }` | - (sends wake-on-LAN magic packets to the device's `macs`) |

`wake_device` fails with `unsupported` while the device has no `macs` (connect once while it is awake) and with
`offline` when no packet could be sent. The packets are local broadcasts and are not relayed: they only reach a
computer on this computer's local network, and only if wake-on-LAN is enabled in its firmware and OS. Whether it
woke up shows in `presence` (the devices list polls every 3 s for 90 s after a wake-up instead of every 15 s).

### History
| Command | Args | Returns |
|---|---|---|
| `list_history` | - | `HistoryEntry[]` (newest first) |
| `clear_history` | - | - (error `locked` while someone is connected to this computer) |

### Viewer
| Command | Args | Returns |
|---|---|---|
| `connect` | `{ id: string; password?: string; remember?: boolean }` | `{ sessionId: string }`; Rust opens window `session-<sessionId>` |
| `session_attach` | `{ sessionId; events: Channel<SessionEvent>; video: Channel<ArrayBuffer> }` | `SessionSnapshot` (current state, so a reloaded window catches up) |
| `session_input` | `{ sessionId; events: InputEvent[] }` | - (send in batches, one call per animation frame) |
| `session_command` | `{ sessionId; command: SessionCommand }` | - |
| `session_retry_with_password` | `{ sessionId; password: string; remember?: boolean }` | - (reconnects the same window with a password) |
| `save_screenshot` | `{ sessionId; png: string }` (base64 PNG of the picture the window shows, in the remote screen's resolution) | `string`: the path, in `Pictures/RemoteControl` (`Downloads/RemoteControl` without a pictures folder), named like recordings; `invalid-argument` if it is not a PNG |
| `accept_host_key_change` | `{ sessionId }` | - (user confirmed a changed host key; re-pin and reconnect) |

```ts
type InputEvent =
  | { t: 'move'; x: number; y: number }                  // 0..1 of the remote display
  | { t: 'button'; button: 'left' | 'right' | 'middle' | 'back' | 'forward'; down: boolean }
  | { t: 'wheel'; dx: number; dy: number }               // pixels, like WheelEvent with deltaMode 0
  | { t: 'key'; code: string; down: boolean }            // KeyboardEvent.code
  | { t: 'text'; text: string }
  | { t: 'release-all' }
  | { t: 'secure-attention' }                            // Ctrl+Alt+Del

type SessionCommand =
  | { t: 'select-display'; id: number }
  | { t: 'quality'; quality: Quality; maxFps: number }  // maxFps 0 = up to the host display's refresh rate
  | { t: 'keyframe' }
  | { t: 'decode-mode'; mode: 'webcodecs' | 'native' }   // native = Rust decodes, video channel carries I420
  | { t: 'audio'; enabled: boolean }
  | { t: 'clipboard-sync'; enabled: boolean }
  | { t: 'chat'; text: string }
  | { t: 'list-dir'; req: number; path: string }          // '' = home folder
  | { t: 'fetch-file'; path: string; saveDir?: string }   // default ~/Downloads
  | { t: 'send-files'; paths: string[]; destDir?: string } // default: host's Downloads
  | { t: 'cancel-file'; id: number }
  | { t: 'restart' }                                    // host feature 'restart'; answered with an 'action' event
  | { t: 'lock-screen' }                                // host feature 'lock'; answered with an 'action' event
  | { t: 'lock-on-disconnect'; enabled: boolean }       // lock the host when this side ends the session
  | { t: 'second-factor'; code: string; trust: boolean } // while 'awaiting-code'; trust = don't ask this device for 30 days
  | { t: 'record'; enabled: boolean; dir?: string }      // record the session to MP4; default folder see below
  | { t: 'disconnect' }

type SessionStatus = 'connecting' | 'handshaking' | 'awaiting-approval'
  | 'awaiting-code'  // the host wants the code from its authenticator app (reason 'wrong-code' after a wrong one)
  | 'connected' | 'reconnecting'
  | 'restarting'   // the host restarts at our request; the session reconnects when it is back (up to 10 min)
  | 'switching'    // someone logs in or out there; the session reconnects in a moment (up to 3 min)
  | 'closed'

type SessionEvent =
  | { type: 'status'; status: SessionStatus; sas?: string; reason?: string; code?: CloseCode }
  | { type: 'host'; name: string; os: Os; hostname: string; displays: DisplayInfo[]; activeDisplay: number; permissions: Permissions; authMode: AuthMode; fingerprint: string; features: string[] }
  | { type: 'video-config'; display: number; width: number; height: number; codec: 'h264' }
  | { type: 'audio-config'; sampleRate: number; channels: number; codec: 'opus' }  // host has audio; packets arrive on the video channel
  | { type: 'cursor-pos'; x: number; y: number; visible: boolean }
  | { type: 'cursor-shape'; id: number; width: number; height: number; hotX: number; hotY: number; png: string } // png = data: URL
  | { type: 'cursor-ref'; id: number }
  | { type: 'stats'; fps: number; kbps: number; rttMs: number /* decimal */; path: PathKind; encoder: string }
  | { type: 'permissions'; permissions: Permissions }
  | { type: 'chat'; from: 'me' | 'peer'; text: string; ts: number }
  | { type: 'clipboard'; direction: 'sent' | 'received'; kind: 'text' | 'image' }
  | { type: 'file'; transfer: FileTransfer }
  | { type: 'dir-listing'; req: number; path: string; entries: DirEntry[]; error: string | null }
  | { type: 'error'; message: string }
  | { type: 'action'; action: 'restart' | 'lock'; error: string | null }  // null = done (restart: started)
  | { type: 'wake-info'; macs: string[] }                // the host's wake-on-LAN addresses, once per connection; the app saves them in SavedDevice.macs
  | { type: 'recording'; active: boolean; path: string | null; startedAt: number /* unix ms */; durationMs: number; bytes: number; error: string | null }

type CloseCode = 'offline' | 'wrong-password' | 'locked-out' | 'denied' | 'password-required' | 'host-key-changed'
  | 'timeout' | 'version' | 'network' | 'peer-left' | 'closed-by-host' | 'closed-by-me'

type SessionSnapshot = { sessionId: string; deviceId: string; status: SessionStatus; sas?: string; code?: CloseCode; reason?: string; host?: Extract<SessionEvent, { type: 'host' }>; video?: Extract<SessionEvent, { type: 'video-config' }> }
```

Video channel (binary, little endian):

```
webcodecs mode: [u32 seq][u8 flags: bit0 = key][u8 0][u8 0][u8 0][u64 ts_us][H.264 Annex B ...]
native mode:    [u32 seq][u8 flags: bit1 = i420][3 x u8 0][u64 ts_us][u32 width][u32 height][Y][U][V]
audio:          [u32 seq][u8 flags: bit2 = opus][3 x u8 0][u64 ts_us][one Opus packet, 20 ms, 48 kHz]
```

Audio is sent only while the viewer enabled it (`{t:'audio', enabled:true}`) and the host granted the audio permission.
The UI decodes Opus with WebCodecs `AudioDecoder` and plays it with ~60 ms of jitter buffer; when `AudioDecoder` is
missing it shows audio as unavailable.

The UI acks nothing itself; Rust acks a frame when it hands it to the channel.

`host.features` lists what the host offers beyond 2.0 (empty for 2.0 hosts): `restart`, `lock`, `autostart` (the
host comes back by itself after a restart), `wake-info`, `login-screen` (nobody is logged in there: view and control
only, and no `lock`). The UI only offers actions the host supports.

Login and logout: when the app and the login screen host take turns, the session goes to `switching`, waits up to
3 minutes for the other one and reconnects like after a restart.

Restart: after `{ type: 'action', action: 'restart', error: null }` the host restarts. When the connection drops
within 2 minutes the session goes to `restarting`, waits until the relay reports the host offline and online again,
and reconnects (a session that used the one-time password asks for approval). It gives up after 10 minutes
(`closed`, code `timeout`). Disconnecting while `restarting` ends the session.

Recording (`{t:'record', enabled}`) saves the session's video as MP4 on this computer: the H.264 frames exactly as
they arrive, without re-encoding, so it costs almost no CPU. Video only, no sound. It works in any session state,
starts at the next key frame and goes on through reconnects. Files go to `dir`, by default `Movies/RemoteControl`
(macOS) or `Videos/RemoteControl` (Windows, Linux; `Downloads/RemoteControl` without a videos folder), named
`RemoteControl - <host name> - 2026-12-06 14.03.mp4`. When the stream's parameters change (another display, a
new resolution or encoder after a quality change or a reconnect) the file is completed and recording continues in
`... (2).mp4`.
`recording` events come on start (`path: null`), when a file is created, about once a second while frames are
written and when it ends: `active: false` with the last `path`, after stop, when the session closes or disconnects,
or with `error` (folder not writable, disk full). A window that attaches during a recording gets the current
`recording` event.

### Host (this computer is being controlled)
| Command | Args | Returns |
|---|---|---|
| `incoming_get` | `{ requestId }` | `{ requestId; viewerName; viewerOs; viewerDeviceId: string \| null; viewerFingerprint: string; knownDevice: boolean; sas: string; permissions: Permissions }` |
| `incoming_respond` | `{ requestId; accept: boolean; permissions?: Permissions }` | - |
| `host_session_update` | `{ sessionId; permissions: Permissions }` | - |
| `host_session_disconnect` | `{ sessionId }` | - |
| `host_chat` | `{ sessionId; text: string }` | - |

## Events (Rust -> all windows, `listen(name)`)

| Event | Payload |
|---|---|
| `app-state` | `AppState` (whenever anything in it changes) |
| `incoming-request` | `{ requestId }` (Rust also opens the `incoming-<requestId>` window and focuses it) |
| `incoming-cancelled` | `{ requestId }` (viewer gave up; the prompt window closes itself) |
| `host-chat` | `{ sessionId; from: 'me' \| 'peer'; text; ts }` |
| `host-file` | `{ sessionId; transfer: FileTransfer }` |
| `host-error` | `{ sessionId: string \| null; message: string }` (e.g. screen can't be shared: missing permission, Wayland). The host overlay and a system notification show it. |
| `history-changed` | `null` (main window only; reload with `list_history`) |

## Updates

The UI uses `@tauri-apps/plugin-updater` directly: check on launch and every 6 hours; when `autoUpdate` is on and
no session is active, download and install silently and relaunch; otherwise show "Update to x.y.z" in the header.
