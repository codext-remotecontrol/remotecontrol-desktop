import type { ChannelLike, Transport } from '../transport'
import { buildH264Packet, buildI420Packet, buildOpusPacket } from '../video/header'
import { formatId, normalizeId } from '../id'
import { browserFileSizes } from '../platform'
import type {
  AccessibilityPane,
  AppEvents,
  AppState,
  ApprovedDevice,
  CloseCode,
  DirEntry,
  DisplayInfo,
  FileTransfer,
  HistoryEntry,
  HostEvent,
  HostSession,
  IncomingRequest,
  InputEvent,
  KeepAwake,
  LoginScreen,
  Os,
  PathKind,
  Permissions,
  Quality,
  SavedDevice,
  SessionCommand,
  SessionEvent,
  SessionSnapshot,
  SessionStatus,
  Settings,
  VideoConfigEvent,
} from '../types'
import { MockScreen } from './screen'
import secondFactorQr from './second-factor-demo.svg?raw'

type Listener = (payload: never) => void

const flags = (() => {
  const search = new URLSearchParams(window.location.search)
  const hashQuery = window.location.hash.split('?')[1]
  const fromHash = new URLSearchParams(hashQuery ?? '')
  const raw = [search.get('mock'), fromHash.get('mock')].filter(Boolean).join(',')
  const set = new Set(
    raw
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean),
  )
  const get = (k: string) => search.get(k) ?? fromHash.get(k)
  return { has: (k: string) => set.has(k), get }
})()

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))
const rand = (a: number, b: number) => a + Math.random() * (b - a)
const randomDigits = (n: number) =>
  Array.from({ length: n }, (_, i) =>
    i === 0 ? 1 + Math.floor(Math.random() * 9) : Math.floor(Math.random() * 10),
  ).join('')
const hex = (n: number) => Array.from({ length: n }, () => Math.floor(Math.random() * 16).toString(16)).join('')
const OTP_ALPHABET = 'abcdefghjkmnpqrstuvwxyz23456789'
const otp = () =>
  Array.from({ length: 6 }, () => OTP_ALPHABET[Math.floor(Math.random() * OTP_ALPHABET.length)]).join('')
const sas = () => String(Math.floor(Math.random() * 1_000_000)).padStart(6, '0')

function err(code: string, message: string) {
  return Object.assign(new Error(message), { code })
}

const now = Date.now()
const HOUR = 3600_000

const SEED_DEVICES: SavedDevice[] = [
  {
    id: '318204576',
    name: 'Studio iMac',
    os: 'macos',
    lastConnected: now - 2 * HOUR,
    hasPassword: true,
    fingerprint: '7F3A 91C2 0B4E D815',
    pinned: true,
    group: null,
    macs: [],
  },
  {
    id: '527913648',
    name: 'Office PC',
    os: 'windows',
    lastConnected: now - 26 * HOUR,
    hasPassword: false,
    fingerprint: 'A0C4 5E19 77B2 3D60',
    pinned: false,
    group: 'Office',
    macs: ['00:00:5e:00:53:10'],
  },
  {
    id: '640172935',
    name: 'Build Server',
    os: 'linux',
    lastConnected: now - 4 * 24 * HOUR,
    hasPassword: true,
    fingerprint: '19DE 0A77 C3F1 5B28',
    pinned: false,
    group: 'Office',
    macs: ['00:00:5e:00:53:20', '00:00:5e:00:53:21'],
  },
  {
    id: '771045280',
    name: "Mom's Laptop",
    os: 'windows',
    lastConnected: now - 12 * 24 * HOUR,
    hasPassword: false,
    fingerprint: null,
    pinned: false,
    group: 'Family',
    macs: ['00:00:5e:00:53:30'],
  },
  {
    id: '905318267',
    name: 'Design MacBook',
    os: 'macos',
    lastConnected: null,
    hasPassword: false,
    fingerprint: null,
    pinned: false,
    group: null,
    macs: [],
  },
]

const MIN = 60_000

function past(
  id: string,
  direction: HistoryEntry['direction'],
  name: string,
  os: Os,
  ago: number,
  minutes: number,
  extra: Partial<HistoryEntry> = {},
): HistoryEntry {
  return {
    id,
    direction,
    deviceId: null,
    name,
    os,
    knownDevice: false,
    fingerprint: null,
    authMode: 'approved',
    startedAt: now - ago,
    endedAt: now - ago + minutes * MIN,
    outcome: 'connected',
    endReason: direction === 'incoming' ? 'closed-by-viewer' : 'closed-by-me',
    ...extra,
  }
}

const SEED_HISTORY: HistoryEntry[] = [
  past('h1', 'outgoing', 'Studio iMac', 'macos', 2 * HOUR, 25, {
    deviceId: '318204576',
    fingerprint: '7F3A 91C2 0B4E D815',
    authMode: 'permanent-password',
  }),
  past('h2', 'incoming', "Daniel's MacBook Pro", 'macos', 5 * HOUR, 12, {
    deviceId: '204718593',
    knownDevice: true,
    fingerprint: '4C1E 8A02 F7B3 61D9',
  }),
  past('h3', 'outgoing', 'Office PC', 'windows', 26 * HOUR, 65, {
    deviceId: '527913648',
    fingerprint: 'A0C4 5E19 77B2 3D60',
  }),
  past('h4', 'outgoing', "Mom's Laptop", 'windows', 3 * 24 * HOUR, 0, {
    deviceId: '771045280',
    authMode: null,
    endedAt: now - 3 * 24 * HOUR + 2_000,
    outcome: 'offline',
    endReason: null,
  }),
  past('h5', 'outgoing', 'Build Server', 'linux', 4 * 24 * HOUR, 8, {
    deviceId: '640172935',
    fingerprint: '19DE 0A77 C3F1 5B28',
    authMode: 'permanent-password',
    endReason: 'closed-by-host',
  }),
  past('h6', 'incoming', 'Support Desk', 'windows', 6 * 24 * HOUR, 18, {
    deviceId: '593120847',
    fingerprint: 'E2B7 0C5A 9D14 68F3',
    authMode: 'one-time-password',
    endReason: 'closed-by-host',
  }),
  past('h7', 'outgoing', '731 204 581', 'other', 9 * 24 * HOUR, 0, {
    deviceId: '731204581',
    os: null,
    authMode: null,
    endedAt: now - 9 * 24 * HOUR + 6_000,
    outcome: 'wrong-password',
    endReason: null,
  }),
  past('h8', 'incoming', "Tom's ThinkPad", 'linux', 12 * 24 * HOUR, 41, {
    deviceId: '862450319',
    knownDevice: true,
    fingerprint: '3B90 D4E1 7A2C 05F8',
    authMode: 'permanent-password',
    endReason: 'network',
  }),
]

/** Wake-on-LAN address a simulated host reports (range reserved for documentation, RFC 7042). */
const macForId = (id: string) => `00:00:5e:00:53:${(Number(id.slice(-2)) + 64).toString(16).padStart(2, '0')}`
/** Offline simulated computers come online this long after a wake-up. */
const WAKE_DELAY = flags.has('instant') ? 3000 : 8000

const defaultPermissions: Permissions = { control: true, clipboard: true, files: true, audio: true }
const loginPermissions: Permissions = { control: true, clipboard: false, files: false, audio: false }

function osForId(id: string, devices: SavedDevice[]): Os {
  const d = devices.find((x) => x.id === id)
  if (d?.os) return d.os
  const last = Number(id[id.length - 1] ?? 0)
  return (['macos', 'windows', 'linux'] as const)[last % 3]
}

function nameForId(id: string, devices: SavedDevice[]): string {
  return devices.find((x) => x.id === id)?.name ?? formatId(id)
}

const HOME: Record<string, DirEntry[]> = (() => {
  const t = (d: number) => now - d * 24 * HOUR
  return {
    '/Users/anna': [
      { name: 'Desktop', isDir: true, size: 0, modified: t(0.2) },
      { name: 'Documents', isDir: true, size: 0, modified: t(1) },
      { name: 'Downloads', isDir: true, size: 0, modified: t(0.1) },
      { name: 'Pictures', isDir: true, size: 0, modified: t(6) },
      { name: 'Projects', isDir: true, size: 0, modified: t(2) },
      { name: 'notes.md', isDir: false, size: 4_812, modified: t(0.5) },
      { name: 'Quarterly Report.pdf', isDir: false, size: 2_481_334, modified: t(3) },
    ],
    '/Users/anna/Desktop': [
      { name: 'Screenshot 2026-12-04.png', isDir: false, size: 1_204_221, modified: t(1) },
      { name: 'todo.txt', isDir: false, size: 312, modified: t(0.3) },
    ],
    '/Users/anna/Documents': [
      { name: 'Invoices', isDir: true, size: 0, modified: t(9) },
      { name: 'Contract Codext.pdf', isDir: false, size: 389_120, modified: t(14) },
      { name: 'Budget 2027.xlsx', isDir: false, size: 58_771, modified: t(2) },
      { name: 'Travel plan.docx', isDir: false, size: 24_002, modified: t(30) },
    ],
    '/Users/anna/Documents/Invoices': [
      { name: 'INV-2026-114.pdf', isDir: false, size: 91_442, modified: t(9) },
      { name: 'INV-2026-115.pdf', isDir: false, size: 88_120, modified: t(4) },
    ],
    '/Users/anna/Downloads': [
      { name: 'RemoteControl-2.0.0.dmg', isDir: false, size: 14_882_001, modified: t(0.1) },
      { name: 'dataset.zip', isDir: false, size: 512_400_112, modified: t(5) },
    ],
    '/Users/anna/Pictures': [
      { name: 'Holiday', isDir: true, size: 0, modified: t(40) },
      { name: 'avatar.jpg', isDir: false, size: 340_115, modified: t(60) },
    ],
    '/Users/anna/Pictures/Holiday': [{ name: 'beach.heic', isDir: false, size: 3_200_441, modified: t(40) }],
    '/Users/anna/Projects': [
      { name: 'remotecontrol', isDir: true, size: 0, modified: t(0.05) },
      { name: 'website', isDir: true, size: 0, modified: t(8) },
    ],
    '/Users/anna/Projects/remotecontrol': [
      { name: 'Cargo.toml', isDir: false, size: 1_572, modified: t(0.05) },
      { name: 'README.md', isDir: false, size: 726, modified: t(1) },
    ],
    '/Users/anna/Projects/website': [],
  }
})()

class Bus {
  private listeners = new Map<string, Set<Listener>>()
  on(name: string, cb: Listener) {
    let set = this.listeners.get(name)
    if (!set) this.listeners.set(name, (set = new Set()))
    set.add(cb)
    return () => set!.delete(cb)
  }
  emit<K extends keyof AppEvents>(name: K, payload: AppEvents[K]) {
    const copy = structuredClone(payload)
    this.listeners.get(name)?.forEach((cb) => cb(copy as never))
  }
}

type Freeze = 'connecting' | 'awaiting' | 'code' | 'connected' | 'switching' | CloseCode | null

class MockSession {
  status: SessionStatus = 'connecting'
  sas?: string
  host?: HostEvent
  video?: VideoConfigEvent
  closeCode?: CloseCode
  private events: ChannelLike<SessionEvent> | null = null
  private videoCh: ChannelLike<ArrayBuffer> | null = null
  private timers: ReturnType<typeof setTimeout>[] = []
  private loop: ReturnType<typeof setInterval> | null = null
  private screens = new Map<number, MockScreen>()
  private display = 1
  private seq = 0
  private forceKey = true
  private native = false
  private quality: Quality = 'balanced'
  private maxFps = 0
  private lastInput = Date.now()
  private cursor = { x: 0.5, y: 0.5 }
  private shift = false
  private wrongTries = 0
  private keyAccepted = false
  private transfers = new Map<number, FileTransfer>()
  private nextTransfer = 1
  private startedAt = performance.now()
  private path: PathKind = 'relay'
  private flowToken = 0
  permissions: Permissions = { ...defaultPermissions }
  /** The other computer shows its login screen; Enter there logs in. */
  private loginScreen = flags.has('loginscreen-host')

  constructor(
    readonly id: string,
    readonly deviceId: string,
    readonly name: string,
    readonly os: Os,
    private password: string | undefined,
    private readonly backend: MockBackend,
    private readonly freeze: Freeze = null,
  ) {}

  attach(events: ChannelLike<SessionEvent>, video: ChannelLike<ArrayBuffer>): SessionSnapshot {
    this.events = events
    this.videoCh = video
    this.forceKey = true
    if (this.status === 'connected') this.replayConnected()
    return {
      sessionId: this.id,
      deviceId: this.deviceId,
      status: this.status,
      sas: this.sas,
      host: this.host,
      video: this.video,
    }
  }

  private emit(e: SessionEvent) {
    this.events?.onmessage(structuredClone(e))
  }

  private later(ms: number, fn: () => void) {
    this.timers.push(setTimeout(fn, ms))
  }

  private setStatus(status: SessionStatus, extra: { sas?: string; code?: CloseCode; reason?: string } = {}) {
    this.status = status
    this.sas = extra.sas
    this.closeCode = extra.code
    this.emit({ type: 'status', status, ...extra })
    this.backend.syncViewerSessions()
    this.backend.historyStatus(this.id, status, extra.code)
  }

  start() {
    const token = ++this.flowToken
    const guard = (fn: () => void) => () => {
      if (token === this.flowToken) fn()
    }
    this.setStatus('connecting')
    if (this.freeze === 'connecting') return
    if (this.freeze === 'awaiting') {
      this.later(
        300,
        guard(() => this.setStatus('awaiting-approval', { sas: '482913' })),
      )
      return
    }
    if (this.freeze === 'code') {
      this.later(
        300,
        guard(() => this.setStatus('awaiting-code')),
      )
      return
    }
    if (this.freeze === 'connected' || this.freeze === 'switching') {
      this.later(
        200,
        guard(() => {
          this.connected(this.loginScreen ? 'permanent-password' : 'approved')
          if (this.freeze === 'switching') this.later(1000, () => this.setStatus('switching'))
        }),
      )
      return
    }
    if (this.freeze) {
      const code = this.freeze
      this.later(
        300,
        guard(() => this.setStatus('closed', { code })),
      )
      return
    }
    const last = this.deviceId[this.deviceId.length - 1]
    this.later(
      600,
      guard(() => {
        if (last === '0') {
          this.later(
            200,
            guard(() => this.setStatus('closed', { code: 'offline' })),
          )
          return
        }
        this.setStatus('handshaking')
        this.later(
          400,
          guard(() => this.afterHandshake(last, guard)),
        )
      }),
    )
  }

  private afterHandshake(last: string, guard: (fn: () => void) => () => void) {
    if (last === '1') {
      const stored = this.backend.devices.find((d) => d.id === this.deviceId)?.hasPassword
      if (!this.password && stored) return this.connected('permanent-password')
      if (!this.password) return this.setStatus('closed', { code: 'password-required' })
      if (this.wrongTries >= 5) return this.setStatus('closed', { code: 'locked-out' })
      if (this.password !== 'demo') {
        this.wrongTries++
        return this.setStatus('closed', { code: this.wrongTries >= 5 ? 'locked-out' : 'wrong-password' })
      }
      return this.connected('permanent-password')
    }
    if (last === '2' && !this.keyAccepted) return this.setStatus('closed', { code: 'host-key-changed' })
    if (last === '3') {
      this.setStatus('awaiting-approval', { sas: sas() })
      this.later(
        4000,
        guard(() => this.setStatus('closed', { code: 'denied' })),
      )
      return
    }
    if (this.password) return this.connected('one-time-password')
    this.setStatus('awaiting-approval', { sas: sas() })
    this.later(
      2500,
      guard(() => this.connected('approved')),
    )
  }

  private displays(): DisplayInfo[] {
    return [
      {
        id: 1,
        name: this.os === 'windows' ? 'DELL U2723QE' : 'Studio Display',
        width: 2560,
        height: 1440,
        scale: 2,
        x: 0,
        y: 0,
        primary: true,
      },
      {
        id: 2,
        name: this.os === 'windows' ? 'Generic PnP Monitor' : 'LG UltraFine',
        width: 1920,
        height: 1080,
        scale: 1,
        x: 2560,
        y: 0,
        primary: false,
      },
      {
        id: 3,
        name: this.os === 'windows' ? 'LG 32UN880' : 'Pro Display XDR',
        width: 3840,
        height: 2160,
        scale: 2,
        x: 4480,
        y: 0,
        primary: false,
      },
    ]
  }

  private screen(): MockScreen {
    let s = this.screens.get(this.display)
    if (!s) {
      const d = this.displays().find((x) => x.id === this.display)!
      s = new MockScreen(d.width, d.height, this.os, this.name, this.loginScreen)
      this.screens.set(this.display, s)
    }
    return s
  }

  private connected(authMode: HostEvent['authMode']) {
    this.startedAt = performance.now()
    this.path = 'relay'
    this.permissions = { ...(this.loginScreen ? loginPermissions : defaultPermissions) }
    this.host = {
      type: 'host',
      name: this.name,
      os: this.os,
      hostname: this.name.toLowerCase().replace(/[^a-z0-9]+/g, '-') + (this.os === 'macos' ? '.local' : ''),
      displays: this.displays(),
      activeDisplay: this.display,
      permissions: this.permissions,
      authMode,
      fingerprint: this.backend.devices.find((d) => d.id === this.deviceId)?.fingerprint ?? '4C1E 8A02 F7B3 61D9',
      features: ['restart', 'wake-info', 'autostart', this.loginScreen ? 'login-screen' : 'lock'],
    }
    const d = this.displays().find((x) => x.id === this.display)!
    this.video = { type: 'video-config', display: d.id, width: d.width, height: d.height, codec: 'h264' }
    this.backend.historyUpdate(this.id, { os: this.os, authMode, fingerprint: this.host.fingerprint })
    this.setStatus('connected')
    this.replayConnected()
    const macs = [macForId(this.deviceId)]
    this.emit({ type: 'wake-info', macs })
    this.backend.markConnected(this.deviceId, this.os, this.host.fingerprint, macs)
    this.startLoop()
    this.later(3000, () => {
      if (this.backend.settings.directConnections) this.path = 'lan'
    })
  }

  private replayConnected() {
    if (this.host) this.emit(this.host)
    if (this.video) this.emit(this.video)
    this.recordingEvent(true, true)
    if (typeof AudioEncoder !== 'undefined')
      this.emit({ type: 'audio-config', sampleRate: 48_000, channels: 2, codec: 'opus' })
    this.emit({ type: 'permissions', permissions: this.permissions })
    void this.sendCursorShape()
    this.forceKey = true
  }

  private async sendCursorShape() {
    const png = await arrowCursorPng()
    this.emit({ type: 'cursor-shape', id: 1, width: 64, height: 64, hotX: 10, hotY: 6, png })
    this.emit({ type: 'cursor-ref', id: 1 })
    this.emit({ type: 'cursor-pos', x: this.cursor.x, y: this.cursor.y, visible: true })
  }

  private startLoop() {
    if (this.loop) clearInterval(this.loop)
    let lastStats = 0
    let bytes = 0
    let idlePhase = 0
    this.loop = setInterval(() => {
      if (this.status !== 'connected') return
      const t = Date.now()
      const s = this.screen()
      s.tick(t)
      if (this.native) {
        const f = s.takeI420(this.forceKey)
        if (f) {
          this.forceKey = false
          const pkt = buildI420Packet(
            this.seq++,
            Math.round((performance.now() - this.startedAt) * 1000),
            f.width,
            f.height,
            f.y,
            f.u,
            f.v,
          )
          this.videoCh?.onmessage(pkt.buffer as ArrayBuffer)
          bytes += pkt.byteLength / 20
        }
      } else {
        const out = s.encode(this.forceKey)
        if (out) {
          this.forceKey = false
          const pkt = buildH264Packet(
            this.seq++,
            out.key,
            Math.round((performance.now() - this.startedAt) * 1000),
            out.data,
          )
          this.videoCh?.onmessage(pkt.buffer as ArrayBuffer)
          bytes += out.key ? pkt.byteLength / 40 : pkt.byteLength / 8
        }
      }
      if (t - this.lastInput > 5000) {
        idlePhase += 0.02
        this.cursor = { x: 0.5 + 0.18 * Math.cos(idlePhase), y: 0.45 + 0.12 * Math.sin(idlePhase * 1.3) }
        this.emit({ type: 'cursor-pos', x: this.cursor.x, y: this.cursor.y, visible: true })
      }
      if (t - lastStats >= 1000) {
        const base = this.quality === 'speed' ? 60 : this.quality === 'quality' ? 30 : 48
        const fps = Math.min(this.maxFps || base, Math.round(base + rand(-3, 2)))
        const kbps = Math.round(
          Math.max((bytes * 8) / 1000, 0) +
            (this.quality === 'quality' ? 9800 : this.quality === 'speed' ? 3200 : 6400) +
            rand(-400, 400),
        )
        const rtt = this.path === 'relay' ? Math.round(rand(19, 27)) : Math.round(rand(3, 6))
        this.emit({
          type: 'stats',
          fps,
          kbps,
          rttMs: rtt,
          path: this.path,
          encoder:
            this.os === 'windows' ? 'Media Foundation H.264' : this.os === 'macos' ? 'VideoToolbox H.264' : 'OpenH264',
        })
        lastStats = t
        bytes = 0
      }
    }, 1000 / 30)
  }

  input(events: InputEvent[]) {
    if (this.status !== 'connected' || !this.permissions.control) return
    this.lastInput = Date.now()
    for (const e of events) {
      if (e.t === 'move') {
        this.cursor = { x: e.x, y: e.y }
        this.emit({ type: 'cursor-pos', x: e.x, y: e.y, visible: true })
      } else if (e.t === 'key') {
        if (this.loginScreen && e.down && e.code === 'Enter') return this.handOver()
        if (e.code.startsWith('Shift')) this.shift = e.down
        else if (e.down) this.screen().key(e.code, this.shift)
      } else if (e.t === 'text') {
        this.screen().text(e.text)
      } else if (e.t === 'release-all') {
        this.shift = false
      }
    }
  }

  command(c: SessionCommand) {
    switch (c.t) {
      case 'select-display': {
        const d = this.displays().find((x) => x.id === c.id)
        if (!d) return
        this.display = d.id
        this.video = { type: 'video-config', display: d.id, width: d.width, height: d.height, codec: 'h264' }
        if (this.host) this.host = { ...this.host, activeDisplay: d.id }
        this.emit(this.video)
        this.forceKey = true
        break
      }
      case 'quality':
        this.quality = c.quality
        this.maxFps = c.maxFps
        break
      case 'keyframe':
        this.forceKey = true
        break
      case 'decode-mode':
        this.native = c.mode === 'native'
        this.forceKey = true
        break
      case 'clipboard-sync':
        if (c.enabled) this.later(12_000, () => this.emit({ type: 'clipboard', direction: 'received', kind: 'text' }))
        break
      case 'chat':
        this.emit({ type: 'chat', from: 'me', text: c.text, ts: Date.now() })
        this.later(1500, () => this.emit({ type: 'chat', from: 'peer', text: replyTo(c.text), ts: Date.now() }))
        break
      case 'list-dir': {
        const path = c.path === '' ? '/Users/anna' : c.path.replace(/\/+$/, '')
        const entries = HOME[path]
        this.later(150, () =>
          this.emit({
            type: 'dir-listing',
            req: c.req,
            path,
            entries: entries ?? [],
            error: entries ? null : 'No such folder',
          }),
        )
        break
      }
      case 'fetch-file': {
        const name = c.path.split('/').pop() ?? 'file'
        const entry = Object.values(HOME)
          .flat()
          .find((e) => e.name === name)
        this.runTransfer(name, entry?.size ?? 1_000_000, 'download', `~/Downloads/${name}`)
        break
      }
      case 'send-files':
        for (const p of c.paths) {
          const name = p.split(/[\\/]/).pop() ?? p
          this.runTransfer(name, browserFileSizes.get(name) ?? Math.round(rand(200_000, 60_000_000)), 'upload')
        }
        break
      case 'cancel-file': {
        const t = this.transfers.get(c.id)
        if (t && (t.status === 'active' || t.status === 'waiting')) {
          t.status = 'cancelled'
          this.emit({ type: 'file', transfer: { ...t } })
        }
        break
      }
      case 'disconnect':
        this.stopRecording()
        this.stop()
        this.setStatus('closed', { code: 'closed-by-me' })
        break
      case 'second-factor':
        if (this.status !== 'awaiting-code') break
        if (c.code === '000000') this.later(300, () => this.setStatus('awaiting-code', { reason: 'wrong-code' }))
        else this.later(300, () => this.connected('permanent-password'))
        break
      case 'lock-screen':
        this.later(200, () => this.emit({ type: 'action', action: 'lock', error: null }))
        break
      case 'restart': {
        const mode = this.host?.authMode ?? 'permanent-password'
        this.emit({ type: 'action', action: 'restart', error: null })
        this.later(800, () => {
          this.stop()
          this.setStatus('restarting')
          this.later(flags.has('instant') ? 4000 : 9000, () => this.connected(mode))
        })
        break
      }
      case 'audio':
        if (c.enabled) void this.startAudio()
        else this.stopAudio()
        break
      case 'record':
        if (c.enabled) this.startRecording()
        else this.stopRecording()
        break
    }
  }

  /** Someone logs in or out there: the other host takes over a moment later. */
  handOver() {
    this.stop()
    this.loginScreen = !this.loginScreen
    this.screens.clear()
    this.setStatus('switching')
    this.later(4000, () => this.connected('permanent-password'))
  }

  /** Simulated recording; `startedAt` can be moved back for screenshots. */
  recording: { startedAt: number; path: string; timer: ReturnType<typeof setInterval> } | null = null

  private recordingEvent(active: boolean, withPath: boolean) {
    const r = this.recording
    if (!r) return
    const ms = Date.now() - r.startedAt
    this.emit({
      type: 'recording',
      active,
      path: withPath ? r.path : null,
      startedAt: r.startedAt,
      durationMs: ms,
      bytes: ms * 310,
      error: null,
    })
  }

  private startRecording() {
    if (this.recording) return
    const d = new Date()
    const p = (n: number) => String(n).padStart(2, '0')
    const stamp = `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}.${p(d.getMinutes())}`
    const path = `/Users/you/Movies/RemoteControl/RemoteControl - ${this.name} - ${stamp}.mp4`
    const timer = setInterval(() => this.recordingEvent(true, true), 1000)
    this.recording = { startedAt: Date.now(), path, timer }
    this.recordingEvent(true, false)
  }

  private stopRecording() {
    if (!this.recording) return
    clearInterval(this.recording.timer)
    this.recordingEvent(false, true)
    this.recording = null
  }

  private runTransfer(name: string, size: number, direction: FileTransfer['direction'], path?: string) {
    const t: FileTransfer = { id: this.nextTransfer++, name, size, transferred: 0, direction, status: 'waiting', path }
    this.transfers.set(t.id, t)
    this.emit({ type: 'file', transfer: { ...t } })
    const speed = 22_000_000
    this.later(300, () => {
      if (t.status !== 'waiting') return
      t.status = 'active'
      const iv = setInterval(() => {
        if (t.status !== 'active') return clearInterval(iv)
        t.transferred = Math.min(t.size, t.transferred + speed / 10 + rand(0, speed / 20))
        if (t.transferred >= t.size) {
          t.status = 'done'
          clearInterval(iv)
        }
        this.emit({ type: 'file', transfer: { ...t } })
      }, 100)
      this.timers.push(iv as unknown as ReturnType<typeof setTimeout>)
    })
  }

  private audio: { encoder: AudioEncoder; timer: ReturnType<typeof setInterval> } | null = null
  private audioSeq = 0

  private async startAudio() {
    if (this.audio || typeof AudioEncoder === 'undefined') return
    const config = { codec: 'opus', sampleRate: 48_000, numberOfChannels: 2, bitrate: 96_000 }
    const support = await AudioEncoder.isConfigSupported(config).catch(() => null)
    if (!support?.supported) return
    const encoder = new AudioEncoder({
      output: (chunk) => {
        const data = new Uint8Array(chunk.byteLength)
        chunk.copyTo(data)
        this.videoCh?.onmessage(buildOpusPacket(this.audioSeq++, chunk.timestamp, data).buffer as ArrayBuffer)
      },
      error: () => this.stopAudio(),
    })
    encoder.configure(config)
    const frames = 960
    let sample = 0
    const notes = [261.63, 329.63, 392.0, 523.25]
    const timer = setInterval(() => {
      const planar = new Float32Array(frames * 2)
      for (let i = 0; i < frames; i++) {
        const t = (sample + i) / 48_000
        const note = notes[Math.floor(t * 2) % notes.length]
        const env = Math.exp(-((t * 2) % 1) * 3)
        const v = 0.12 * env * Math.sin(2 * Math.PI * note * t)
        planar[i] = v
        planar[frames + i] = v
      }
      const data = new AudioData({
        format: 'f32-planar',
        sampleRate: 48_000,
        numberOfFrames: frames,
        numberOfChannels: 2,
        timestamp: Math.round((sample / 48_000) * 1e6),
        data: planar,
      })
      sample += frames
      encoder.encode(data)
      data.close()
    }, 20)
    this.audio = { encoder, timer }
  }

  private stopAudio() {
    if (!this.audio) return
    clearInterval(this.audio.timer)
    try {
      this.audio.encoder.close()
    } catch {
      /* closed */
    }
    this.audio = null
  }

  retry(password: string) {
    this.stop()
    this.password = password
    this.start()
  }

  acceptKey() {
    this.keyAccepted = true
    this.stop()
    this.start()
  }

  stop() {
    this.stopAudio()
    this.flowToken++
    this.timers.forEach((t) => clearTimeout(t))
    this.timers = []
    if (this.loop) clearInterval(this.loop)
    this.loop = null
  }
}

function replyTo(text: string) {
  const t = text.toLowerCase()
  if (t.includes('?')) return 'Good question, give me a second.'
  if (t.startsWith('hi') || t.startsWith('hello') || t.startsWith('hallo')) return 'Hi! I can see you now.'
  return 'Thanks, got it.'
}

let cursorPng: Promise<string> | null = null
function arrowCursorPng(): Promise<string> {
  if (cursorPng) return cursorPng
  cursorPng = (async () => {
    const c = document.createElement('canvas')
    c.width = 64
    c.height = 64
    const ctx = c.getContext('2d')!
    ctx.scale(2, 2)
    const path = new Path2D('M5 3 L5 25 L10.5 19.8 L14.2 28.4 L18 26.8 L14.4 18.4 L21.6 18.4 Z')
    ctx.lineJoin = 'round'
    ctx.lineWidth = 2.2
    ctx.strokeStyle = '#ffffff'
    ctx.shadowColor = 'rgba(0,0,0,0.35)'
    ctx.shadowBlur = 2
    ctx.shadowOffsetY = 0.6
    ctx.stroke(path)
    ctx.shadowColor = 'transparent'
    ctx.fillStyle = '#000000'
    ctx.fill(path)
    return c.toDataURL('image/png')
  })()
  return cursorPng
}

function keepAwake(on: boolean): KeepAwake {
  const flag = flags.get('awake') as KeepAwake['state'] | null
  return {
    state: on ? flag || 'on' : 'off',
    hasLid: !flags.has('desktop'),
    error: flag === 'failed' ? 'systemd-logind: Access denied' : undefined,
  }
}

function loginScreen(): LoginScreen {
  const notes: LoginScreen['notes'] = []
  if (flags.has('filevault')) notes.push('disk-encryption')
  if (flags.has('wayland')) notes.push('wayland-login')
  if (flags.has('loginscreen-unsupported'))
    return { state: 'unsupported', reason: 'Move RemoteControl to the Applications folder first', notes }
  if (flags.has('loginscreen-foreign')) return { state: 'foreign', notes }
  return {
    state: flags.has('loginscreen') ? 'on' : 'off',
    notes,
    error: flags.has('loginscreen-error') ? 'Screen Recording is not allowed' : undefined,
  }
}

export class MockBackend {
  readonly bus = new Bus()
  settings: Settings
  devices: SavedDevice[]
  private state: AppState
  private sessions = new Map<string, MockSession>()
  private requests = new Map<string, IncomingRequest & { timer: ReturnType<typeof setTimeout> }>()
  private hostSessions: HostSession[] = []
  private approved: ApprovedDevice[] = [
    {
      fingerprint: '3B7C 19A0 E4D2 8F61',
      deviceIds: ['204718593'],
      name: "Daniel's MacBook Pro",
      approvedAt: Date.now() - 3 * 24 * HOUR,
    },
    { fingerprint: 'C08E 5A31 77D4 02BF', deviceIds: ['661930472'], name: 'Office iMac', approvedAt: Date.now() - 41 * 24 * HOUR },
  ]
  private history: HistoryEntry[]
  private woken = new Map<string, number>()

  constructor() {
    const lang = flags.get('lang')
    this.settings = {
      deviceName: "Anna's MacBook Pro",
      relayUrl: null,
      launchAtLogin: true,
      keepAwake: flags.has('awake'),
      acceptIncoming: 'ask',
      oneTimePassword: true,
      directConnections: true,
      defaultQuality: 'balanced',
      maxFps: 0,
      defaultPermissions: { ...defaultPermissions },
      syncClipboard: true,
      theme: flags.has('dark') ? 'dark' : flags.has('light') ? 'light' : 'system',
      language: lang === 'de' || lang === 'en' ? lang : 'system',
      autoUpdate: !flags.has('update'),
      lockOnSessionEnd: false,
      approvedDevicesOnly: flags.has('unattended'),
    }
    this.devices = flags.has('empty') ? [] : SEED_DEVICES.map((d) => ({ ...d }))
    this.history = flags.has('empty') ? [] : SEED_HISTORY.map((e) => ({ ...e }))
    const os = (flags.get('os') as Os | null) ?? 'macos'
    const needsPerms = flags.has('permissions') && os === 'macos'
    this.state = {
      deviceId: '482913305',
      deviceName: this.settings.deviceName,
      version: '2.0.0',
      os,
      relay: { url: 'wss://rc-relay.codext.de', custom: false, status: 'connecting' },
      oneTimePassword: 'k7m2xq',
      permanentPasswordSet: flags.has('unattended') || flags.has('loginscreen'),
      permissions: {
        screenRecording: os !== 'macos' ? 'not-needed' : needsPerms ? 'denied' : 'granted',
        accessibility: os !== 'macos' ? 'not-needed' : needsPerms ? 'unknown' : 'granted',
        accessibilityPane: (flags.get('pane') as AccessibilityPane | null) ?? 'protectionOverride',
      },
      hostSessions: [],
      viewerSessions: [],
      secondFactor: flags.has('2fa'),
      trustedDevices: flags.has('2fa') ? 2 : 0,
      loginScreen: loginScreen(),
      keepAwake: keepAwake(this.settings.keepAwake),
    }
    const offline = flags.has('offline')
    setTimeout(
      () => {
        this.state.relay = offline
          ? { ...this.state.relay, status: 'offline', error: 'No internet connection' }
          : { ...this.state.relay, status: 'online', error: undefined }
        this.publish()
      },
      flags.has('instant') ? 0 : 900,
    )
    if (flags.has('host')) setTimeout(() => this.addHostSession(), 50)
  }

  private publish() {
    this.state.hostSessions = this.hostSessions.map((h) => ({ ...h }))
    this.bus.emit('app-state', this.state)
  }

  syncViewerSessions() {
    this.state.viewerSessions = [...this.sessions.values()]
      .filter((s) => s.status !== 'closed')
      .map((s) => ({ sessionId: s.id, deviceId: s.deviceId, name: s.name }))
    this.publish()
  }

  private historyChanged() {
    this.bus.emit('history-changed', null)
  }

  historyUpdate(id: string, patch: Partial<HistoryEntry>) {
    const e = this.history.find((x) => x.id === id)
    if (!e) return
    Object.assign(e, patch)
    this.historyChanged()
  }

  /** One window is one entry: reconnects keep it open, a retry after it closed reopens it. */
  historyStatus(id: string, status: SessionStatus, code?: CloseCode) {
    const e = this.history.find((x) => x.id === id)
    if (!e) return
    const open = e.endedAt == null && e.endReason == null
    if (status === 'connected') {
      if (open && e.outcome === 'connected') return
      Object.assign(e, { outcome: 'connected', endedAt: null, endReason: null })
    } else if (status === 'closed') {
      if (!open) return
      const c = code ?? 'closed-by-me'
      if (e.outcome === 'connected') Object.assign(e, { endedAt: Date.now(), endReason: c })
      else Object.assign(e, { endedAt: Date.now(), outcome: c })
    } else if (open) {
      return
    } else {
      Object.assign(e, { endedAt: null, endReason: null, outcome: e.outcome === 'connected' ? 'connected' : null })
    }
    this.historyChanged()
  }

  private historyAdd(entry: HistoryEntry) {
    this.history.unshift(entry)
    this.history.length = Math.min(this.history.length, 500)
    this.historyChanged()
  }

  markConnected(id: string, os: Os, fingerprint: string, macs: string[]) {
    const d = this.devices.find((x) => x.id === id)
    if (d) {
      d.lastConnected = Date.now()
      d.os = os
      d.fingerprint = fingerprint
      d.macs = macs
    }
  }

  private session(id: string): MockSession {
    let s = this.sessions.get(id)
    if (!s) {
      const m = /^demo(?:-([a-z-]+))?$/.exec(id)
      if (m) {
        const scenario = m[1] ?? 'connected'
        const freeze: Freeze =
          scenario === 'awaiting' || scenario === 'code'
            ? scenario
            : scenario === 'connecting'
              ? 'connecting'
              : scenario === 'connected' || scenario === 'switching'
                ? scenario
                : (scenario as CloseCode)
        const os = (flags.get('hostos') as Os | null) ?? 'macos'
        const demo = this.devices.find((d) => d.os === os) ?? SEED_DEVICES[0]
        s = new MockSession(id, demo.id, demo.name, os, undefined, this, freeze)
      } else {
        const deviceId = normalizeId(id.split('-')[0]) ?? '318204576'
        s = new MockSession(
          id,
          deviceId,
          nameForId(deviceId, this.devices),
          osForId(deviceId, this.devices),
          undefined,
          this,
        )
      }
      this.sessions.set(id, s)
      s.start()
    }
    return s
  }

  private addHostSession(): HostSession {
    const h: HostSession = {
      sessionId: hex(16),
      viewerName: "Daniel's MacBook Pro",
      viewerOs: 'macos',
      viewerDeviceId: '204718593',
      startedAt: Date.now() - (flags.has('host') ? 192_000 : 0),
      authMode: 'approved',
      permissions: { ...this.settings.defaultPermissions },
      path: 'relay',
    }
    this.hostSessions.push(h)
    this.publish()
    this.historyAdd({
      id: h.sessionId,
      direction: 'incoming',
      deviceId: h.viewerDeviceId,
      name: h.viewerName,
      os: h.viewerOs,
      knownDevice: true,
      fingerprint: '4C1E 8A02 F7B3 61D9',
      authMode: h.authMode,
      startedAt: h.startedAt,
      endedAt: null,
      outcome: 'connected',
      endReason: null,
    })
    setTimeout(() => {
      h.path = 'lan'
      this.publish()
    }, 3000)
    setTimeout(
      () =>
        this.bus.emit('host-chat', {
          sessionId: h.sessionId,
          from: 'peer',
          text: "Hi! I'm connected now.",
          ts: Date.now(),
        }),
      2000,
    )
    return h
  }

  async handle(cmd: string, a: Record<string, unknown>): Promise<unknown> {
    await sleep(rand(8, 30))
    switch (cmd) {
      case 'app_state':
        return structuredClone({ ...this.state, hostSessions: this.hostSessions })
      case 'get_settings':
        return structuredClone(this.settings)
      case 'update_settings': {
        const patch = a.patch as Partial<Settings>
        if (patch.keepAwake !== undefined) {
          await sleep(1000)
          if (flags.has('awake-cancel')) throw err('cancelled', 'Cancelled')
          this.state.keepAwake = keepAwake(patch.keepAwake)
          this.publish()
        }
        this.settings = { ...this.settings, ...patch }
        if (patch.deviceName !== undefined) this.state.deviceName = patch.deviceName
        if (patch.oneTimePassword !== undefined) this.state.oneTimePassword = patch.oneTimePassword ? otp() : null
        if (patch.relayUrl !== undefined) {
          this.state.relay = {
            url: patch.relayUrl ?? 'wss://rc-relay.codext.de',
            custom: !!patch.relayUrl,
            status: 'connecting',
          }
          this.publish()
          setTimeout(() => {
            this.state.relay = { ...this.state.relay, status: 'online' }
            this.publish()
          }, 1000)
        }
        this.publish()
        return structuredClone(this.settings)
      }
      case 'refresh_one_time_password':
        this.state.oneTimePassword = otp()
        this.publish()
        return this.state.oneTimePassword
      case 'set_permanent_password':
        this.state.permanentPasswordSet = !!a.password
        if (!a.password) this.state.secondFactor = false
        this.publish()
        return null
      case 'login_screen_enable':
      case 'login_screen_disable': {
        const on = cmd === 'login_screen_enable'
        if (on && !this.state.permanentPasswordSet) throw err('password-needed', 'Set a permanent password first')
        await sleep(1000)
        if (flags.has('loginscreen-cancel')) throw err('cancelled', 'Cancelled')
        this.state.loginScreen = { ...this.state.loginScreen, state: on ? 'on' : 'off' }
        if (on) this.settings.launchAtLogin = true
        this.publish()
        return null
      }
      case 'second_factor_setup':
        return {
          secret: 'JBSW Y3DP EHPK 3PXP JBSW Y3DP EHPK 3PXP',
          uri: 'otpauth://totp/RemoteControl%3AAnna%27s%20MacBook%20Pro?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=RemoteControl',
          qrSvg: secondFactorQr,
        }
      case 'second_factor_enable':
        if (!/^\d{6}$/.test(String(a.code)) || a.code === '000000')
          throw err('invalid-argument', 'This code is not right. Check the time on both devices and try the current code.')
        this.state.secondFactor = true
        this.state.trustedDevices = 0
        this.publish()
        return null
      case 'second_factor_disable':
        this.state.secondFactor = false
        this.state.trustedDevices = 0
        this.publish()
        return null
      case 'list_approved_devices':
        return structuredClone(this.approved)
      case 'forget_approved_device':
        this.approved = this.approved.filter((d) => d.fingerprint !== a.fingerprint)
        this.publish()
        return null
      case 'forget_trusted_devices':
        this.state.trustedDevices = 0
        this.publish()
        return null
      case 'test_relay': {
        const url = String(a.url)
        await sleep(350)
        if (!/^wss?:\/\/[^\s/]+/.test(url)) return { ok: false, error: 'Invalid URL' }
        if (url.includes('offline')) return { ok: false, error: 'Connection refused' }
        return { ok: true, latencyMs: Math.round(rand(18, 60)) }
      }
      case 'request_permission': {
        const kind = a.kind as 'screenRecording' | 'accessibility'
        setTimeout(() => {
          this.state.permissions = { ...this.state.permissions, [kind]: 'granted' }
          this.publish()
        }, 1500)
        return null
      }
      case 'open_permission_settings':
        return null
      case 'qr_code':
        return secondFactorQr
      case 'copy_text':
        await navigator.clipboard?.writeText(String(a.text)).catch(() => {})
        return null
      case 'list_devices':
        return structuredClone(this.devices)
      case 'list_history':
        return structuredClone(this.history)
      case 'clear_history':
        if (this.hostSessions.length) throw err('locked', 'Someone is connected to this computer')
        this.history = []
        this.historyChanged()
        return null
      case 'save_device': {
        const id = normalizeId(String(a.id))
        if (!id) throw err('invalid-id', 'Invalid ID')
        let d = this.devices.find((x) => x.id === id)
        if (!d) {
          d = {
            id,
            name: formatId(id),
            os: null,
            lastConnected: null,
            hasPassword: false,
            fingerprint: null,
            pinned: false,
            group: null,
            macs: [],
          }
          this.devices.push(d)
        }
        if (typeof a.group === 'string' && a.group.trim().length > 40)
          throw err('invalid-argument', 'A group name has at most 40 characters')
        if (typeof a.name === 'string' && a.name.trim()) d.name = a.name.trim()
        if (a.group !== undefined) d.group = typeof a.group === 'string' && a.group.trim() ? a.group.trim() : null
        if (a.password !== undefined) d.hasPassword = !!a.password
        if (typeof a.pinned === 'boolean') d.pinned = a.pinned
        return structuredClone(d)
      }
      case 'remove_device':
        this.devices = this.devices.filter((d) => d.id !== a.id)
        return null
      case 'save_screenshot': {
        const s = this.sessions.get(String(a.sessionId))
        if (!s) throw err('not-found', 'This session has ended')
        if (!String(a.png).startsWith('iVBORw0KGgo')) throw err('invalid-argument', 'Not a PNG image')
        const d = new Date()
        const p = (n: number) => String(n).padStart(2, '0')
        const stamp = `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}.${p(d.getMinutes())}`
        return `/Users/you/Pictures/RemoteControl/RemoteControl - ${s.name} - ${stamp}.png`
      }
      case 'wake_device': {
        const d = this.devices.find((x) => x.id === normalizeId(String(a.id)))
        if (!d) throw err('not-found', 'This device is not in the list')
        if (!d.macs.length)
          throw err(
            'unsupported',
            'Connect to this computer once while it is awake, then it can be woken up from here.',
          )
        await sleep(150)
        this.woken.set(d.id, Date.now())
        return null
      }
      case 'presence': {
        const out: Record<string, { online: boolean; lastSeen: number | null }> = {}
        for (const id of a.ids as string[]) {
          const woke = this.woken.get(id)
          const offline = id.endsWith('0') && !(woke !== undefined && Date.now() - woke >= WAKE_DELAY)
          out[id] = { online: !offline, lastSeen: offline ? Date.now() - 5 * HOUR : Date.now() }
        }
        return out
      }
      case 'connect': {
        const id = normalizeId(String(a.id))
        if (!id) throw err('invalid-id', 'This ID is not valid.')
        if (this.state.relay.status !== 'online') throw err('offline', 'You are offline.')
        const sid = `${id}-${hex(6)}`
        let d = this.devices.find((x) => x.id === id)
        if (!d) {
          d = {
            id,
            name: formatId(id),
            os: null,
            lastConnected: Date.now(),
            hasPassword: false,
            fingerprint: null,
            pinned: false,
            group: null,
            macs: [],
          }
          this.devices.push(d)
        }
        d.lastConnected = Date.now()
        if (a.remember && a.password) d.hasPassword = true
        this.historyAdd({
          id: sid,
          direction: 'outgoing',
          deviceId: id,
          name: d.name,
          os: d.os,
          knownDevice: false,
          fingerprint: null,
          authMode: null,
          startedAt: Date.now(),
          endedAt: null,
          outcome: null,
          endReason: null,
        })
        const s = new MockSession(
          sid,
          id,
          nameForId(id, this.devices),
          osForId(id, this.devices),
          (a.password as string) || undefined,
          this,
        )
        this.sessions.set(sid, s)
        s.start()
        window.location.hash = `#/session/${sid}`
        return { sessionId: sid }
      }
      case 'session_attach': {
        const s = this.session(String(a.sessionId))
        return s.attach(a.events as ChannelLike<SessionEvent>, a.video as ChannelLike<ArrayBuffer>)
      }
      case 'session_input':
        this.sessions.get(String(a.sessionId))?.input(a.events as InputEvent[])
        return null
      case 'session_command':
        this.session(String(a.sessionId)).command(a.command as SessionCommand)
        return null
      case 'session_retry_with_password':
        this.session(String(a.sessionId)).retry(String(a.password))
        return null
      case 'accept_host_key_change':
        this.session(String(a.sessionId)).acceptKey()
        return null
      case 'incoming_get': {
        const id = String(a.requestId)
        let r = this.requests.get(id)
        if (!r && id.startsWith('demo')) {
          r = {
            requestId: id,
            viewerName: "Daniel's MacBook Pro",
            viewerOs: 'macos',
            viewerDeviceId: '204718593',
            sas: '482913',
            permissions: { ...this.settings.defaultPermissions },
            timer: setTimeout(() => {}, 0),
          }
          this.requests.set(id, r)
        }
        if (!r) throw err('not-found', 'Request not found')
        const { timer: _t, ...rest } = r
        void _t
        return structuredClone(rest)
      }
      case 'incoming_respond': {
        const r = this.requests.get(String(a.requestId))
        if (!r) throw err('not-found', 'Request not found')
        clearTimeout(r.timer)
        this.requests.delete(r.requestId)
        if (a.accept) {
          const h = this.addHostSession()
          h.viewerName = r.viewerName
          if (a.permissions) h.permissions = a.permissions as Permissions
          this.publish()
        }
        return null
      }
      case 'host_session_update': {
        const h = this.hostSessions.find((x) => x.sessionId === a.sessionId)
        if (!h) throw err('not-found', 'Session not found')
        h.permissions = a.permissions as Permissions
        this.publish()
        return null
      }
      case 'host_session_disconnect':
        this.hostSessions = this.hostSessions.filter((x) => x.sessionId !== a.sessionId)
        this.publish()
        this.historyUpdate(String(a.sessionId), { endedAt: Date.now(), endReason: 'closed-by-host' })
        return null
      case 'host_chat': {
        const sid = String(a.sessionId)
        this.bus.emit('host-chat', { sessionId: sid, from: 'me', text: String(a.text), ts: Date.now() })
        setTimeout(
          () =>
            this.bus.emit('host-chat', { sessionId: sid, from: 'peer', text: replyTo(String(a.text)), ts: Date.now() }),
          2000,
        )
        return null
      }
      case 'debug_action':
        return this.debug(String(a.action))
      default:
        throw err('unsupported', `Unknown command ${cmd}`)
    }
  }

  private debug(action: string) {
    switch (action) {
      case 'incoming': {
        if (this.settings.acceptIncoming === 'off') return null
        const requestId = hex(12)
        const timer = setTimeout(() => {
          this.requests.delete(requestId)
          this.bus.emit('incoming-cancelled', { requestId })
        }, 30_000)
        this.requests.set(requestId, {
          requestId,
          viewerName: "Daniel's MacBook Pro",
          viewerOs: 'macos',
          viewerDeviceId: randomDigits(9),
          sas: sas(),
          permissions: { ...this.settings.defaultPermissions },
          timer,
        })
        this.bus.emit('incoming-request', { requestId })
        window.open(`#/incoming/${requestId}`, '_blank', 'width=420,height=340')
        return null
      }
      case 'relay-offline':
        this.state.relay = { ...this.state.relay, status: 'offline', error: 'No internet connection' }
        this.publish()
        return null
      case 'relay-online':
        this.state.relay = { ...this.state.relay, status: 'online', error: undefined }
        this.publish()
        return null
      case 'permissions-denied':
        this.state.permissions = { ...this.state.permissions, screenRecording: 'denied', accessibility: 'denied' }
        this.publish()
        return null
      case 'host-session':
        this.addHostSession()
        return null
      default:
        throw err('unsupported', `Unknown debug action ${action}`)
    }
  }
}

export function createMockTransport(): Transport {
  const backend = new MockBackend()
  ;(window as unknown as { __rcMock: MockBackend }).__rcMock = backend
  return {
    isTauri: false,
    invoke: async <T>(cmd: string, args?: Record<string, unknown>) => (await backend.handle(cmd, args ?? {})) as T,
    listen: async (name, cb) => backend.bus.on(name, cb as Listener),
    channel: <T>(onmessage: (m: T) => void) => ({ onmessage }),
  }
}
