import { Asset } from 'expo-asset'
import { File, Paths } from 'expo-file-system'
import { EventEmitter } from 'expo'
import { Storage } from 'expo-sqlite/kv-store'

import type { RemoteEngine as NativeEngine } from '../../modules/remote-engine'
import type {
  ConnectOptions,
  FileTransfer,
  Presence,
  SessionCommand,
  SessionEvent,
} from '../../modules/remote-engine/types'
import type { Computer } from '../../src/state/computers'
import { computers, hostInfo, listFolder, type MockComputer } from './computers'

type Events = { onSessionEvent: (e: { session: string; event: SessionEvent }) => void }

type Session = {
  computer: MockComputer
  options: ConnectOptions
  display: number
  connected: boolean
  timers: ReturnType<typeof setTimeout>[]
  tries: number
}

const events = new EventEmitter<Events>()
const sessions = new Map<string, Session>()
const SAS = '482913'
let next = 1
let transferId = 1

const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

const find = (id: string): MockComputer =>
  computers.find((c) => c.id === id) ?? { ...computers[0]!, id, name: 'New computer', authMode: 'one-time-password' }

function send(session: string, event: SessionEvent) {
  if (sessions.has(session)) events.emit('onSessionEvent', { session, event })
}

function after(session: string, ms: number, run: () => void) {
  const s = sessions.get(session)
  s?.timers.push(setTimeout(() => sessions.has(session) && run(), ms))
}

/** Where a mock session shows its picture; `RemoteScreen` asks for it. */
export function mockPicture(session: string): { source: number; aspect: number; os: string } | null {
  const s = sessions.get(session)
  if (!s?.connected) return null
  const index = s.computer.displays.findIndex((d) => d.id === s.display)
  const display = s.computer.displays[index]!
  return { source: s.computer.pictures[index]!, aspect: display.width / display.height, os: s.computer.os }
}

function videoConfig(session: string) {
  const s = sessions.get(session)!
  const d = s.computer.displays.find((x) => x.id === s.display)!
  send(session, { type: 'video-config', display: d.id, width: d.width, height: d.height, codec: 'h264' })
}

function connected(session: string) {
  const s = sessions.get(session)
  if (!s) return
  s.connected = true
  send(session, { type: 'host', ...hostInfo(s.computer, s.display) })
  send(session, { type: 'status', status: 'connected' })
  send(session, { type: 'wake-info', macs: ['aa:bb:cc:dd:ee:ff'] })
  videoConfig(session)
  const stats = () => {
    send(session, {
      type: 'stats',
      fps: 58 + Math.round(Math.random() * 2),
      kbps: 8200,
      rttMs: 3 + Math.random() * 2,
      path: s.computer.os === 'windows' ? 'relay' : 'direct',
      encoder: 'mock',
    })
    after(session, 1000, stats)
  }
  after(session, 400, stats)
  if (s.computer.fate === 'closes') {
    after(session, 3000, () => send(session, { type: 'status', status: 'closed', code: 'closed-by-host' }))
  }
  if (s.computer.fate === 'drops' && s.tries++ === 0) {
    after(session, 3000, () => {
      send(session, { type: 'status', status: 'reconnecting' })
      after(session, 6000, () => connected(session))
    })
  }
}

function closed(session: string, code: Extract<SessionEvent, { type: 'status' }>['code']) {
  send(session, { type: 'status', status: 'closed', code })
}

function begin(session: string) {
  const s = sessions.get(session)!
  const { fate } = s.computer
  send(session, { type: 'status', status: 'connecting' })
  if (fate === 'offline') return after(session, 700, () => closed(session, 'offline'))
  if (fate === 'version') return after(session, 700, () => closed(session, 'version'))
  after(session, 250, () => {
    send(session, { type: 'status', status: 'handshaking' })
    after(session, 250, () => {
      if (fate === 'approval' || fate === 'denied') {
        send(session, { type: 'status', status: 'awaiting-approval', sas: SAS })
        after(session, 6000, () => (fate === 'approval' ? connected(session) : closed(session, 'denied')))
      } else if (fate === 'second-factor') send(session, { type: 'status', status: 'awaiting-code' })
      else if (fate === 'wrong-password' && s.options.password !== 'test') closed(session, 'wrong-password')
      else if (fate === 'locked-out') closed(session, 'locked-out')
      else if (fate === 'changed-key') closed(session, 'host-key-changed')
      else connected(session)
    })
  })
}

function runTransfer(session: string, transfer: FileTransfer) {
  const step = () => {
    const s = cancelled.has(transfer.id)
    if (s) return send(session, { type: 'file', transfer: { ...transfer, status: 'cancelled' } })
    transfer = {
      ...transfer,
      status: 'active',
      transferred: Math.min(transfer.size, transfer.transferred + transfer.size / 12),
    }
    if (transfer.transferred < transfer.size) {
      send(session, { type: 'file', transfer })
      return after(session, 250, step)
    }
    const file = new File(Paths.cache, transfer.name)
    if (transfer.direction === 'download') file.write('A file from the mock computer.')
    const path = decodeURIComponent(file.uri.replace('file://', ''))
    send(session, { type: 'file', transfer: { ...transfer, status: 'done', path } })
  }
  step()
}

const cancelled = new Set<number>()

function run(session: string, command: SessionCommand) {
  const s = sessions.get(session)
  if (!s) return
  switch (command.t) {
    case 'select-display':
      s.display = command.id
      return after(session, 120, () => videoConfig(session))
    case 'chat':
      send(session, { type: 'chat', from: 'me', text: command.text, ts: Date.now() })
      return after(session, 1500, () =>
        send(session, { type: 'chat', from: 'peer', text: 'Thanks, I can see it now.', ts: Date.now() }),
      )
    case 'list-dir': {
      const path = command.path || '/Users/anna'
      const error = path.endsWith('/Movies') ? 'Permission denied' : null
      return after(session, 200, () =>
        send(session, { type: 'dir-listing', req: command.req, path, entries: error ? [] : listFolder(path), error }),
      )
    }
    case 'fetch-file': {
      const name = command.path.split('/').pop()!
      return runTransfer(session, {
        id: transferId++,
        name,
        size: 2_400_000,
        transferred: 0,
        direction: 'download',
        status: 'waiting',
      })
    }
    case 'send-files':
      for (const path of command.paths) {
        runTransfer(session, {
          id: transferId++,
          name: path.split('/').pop()!,
          size: 1_800_000,
          transferred: 0,
          direction: 'upload',
          status: 'waiting',
        })
      }
      return
    case 'cancel-file':
      return void cancelled.add(command.id)
    case 'lock-screen':
      return after(session, 300, () => send(session, { type: 'action', action: 'lock', error: null }))
    case 'restart':
      send(session, { type: 'action', action: 'restart', error: null })
      after(session, 800, () => send(session, { type: 'status', status: 'restarting' }))
      return after(session, 8000, () => connected(session))
    case 'second-factor':
      if (command.code === '123456') return after(session, 400, () => connected(session))
      return after(session, 400, () => send(session, { type: 'status', status: 'awaiting-code', reason: 'wrong-code' }))
    case 'record': {
      const recording = { startedAt: Date.now(), durationMs: 0, bytes: 0, error: null }
      if (command.enabled) return send(session, { type: 'recording', active: true, path: null, ...recording })
      const file = new File(Paths.cache, 'RemoteControl - Mock.mp4')
      file.write('mock')
      const path = decodeURIComponent(file.uri.replace('file://', ''))
      return send(session, { type: 'recording', active: false, path, ...recording })
    }
  }
}

async function copyPicture(source: number): Promise<string> {
  const asset = await Asset.fromModule(source).downloadAsync()
  const copy = new File(Paths.cache, `snapshot-${Date.now()}-${source}.jpg`)
  new File(asset.localUri!).copySync(copy)
  return copy.uri
}

const engine = {
  addListener: events.addListener.bind(events),
  initialize: () => true,
  fingerprint: () => '7D20 E91A 44C8 03FB 9A6E B512',
  hostFingerprint: () => '19E3 5A70 D2BC 88F1 0C47 6EAD',
  forgetHost: () => {},
  async presence(ids: string[]) {
    await wait(300)
    const out: Presence = {}
    for (const id of ids) {
      const c = find(id)
      const offline = c.fate === 'offline'
      out[id] = { online: !offline, lastSeen: c.lastSeen === null ? null : Date.now() + c.lastSeen }
    }
    return out
  },
  async checkRelay(url: string) {
    await wait(700)
    return url.includes('example') ? { ok: false, error: 'timeout' } : { ok: true, latencyMs: 23, version: '2.0.4' }
  },
  wake: async (macs: string[]) => macs.length,
  connect(options: ConnectOptions) {
    const session = `mock-${next++}`
    sessions.set(session, {
      computer: find(options.deviceId),
      options,
      display: 1,
      connected: false,
      timers: [],
      tries: 0,
    })
    setTimeout(() => sessions.has(session) && begin(session), 0)
    return session
  },
  disconnect(session: string) {
    sessions.get(session)?.timers.forEach(clearTimeout)
    sessions.delete(session)
  },
  command: run,
  retryWithPassword(session: string, password: string) {
    const s = sessions.get(session)
    if (!s) return
    s.options = { ...s.options, password }
    begin(session)
  },
  acceptHostKey(session: string) {
    send(session, { type: 'status', status: 'connecting' })
    after(session, 500, () => connected(session))
  },
  offeredFingerprint: () => 'A41C 09F2 77BE 5D10 C3E8 1F64',
  text: () => {},
  tapKey: () => {},
  keyDown: () => {},
  keyUp: () => {},
  sendClipboard: async () => 'text' as const,
  async snapshot(session: string) {
    const picture = mockPicture(session)
    return picture ? copyPicture(picture.source) : null
  },
}

/** Fills the list on a fresh install, so that every state is one tap away. */
async function seed() {
  if (process.env.EXPO_PUBLIC_MOCK_SEED !== '1' || Storage.getItemSync('computers')) return
  const MINUTE = 60_000
  const shown = computers.slice(0, 7)
  const { keepPicture } = await import('../../src/state/pictures')
  const { useComputers } = await import('../../src/state/computers')
  const list: Computer[] = []
  // One after the other: some share a picture, and two downloads of one file get in each other's way.
  for (const [i, c] of shown.entries()) {
    list.push({
      id: c.id,
      name: c.name,
      renamed: false,
      os: c.os,
      fingerprint: null,
      macs: ['aa:bb:cc:dd:ee:ff'],
      relay: null,
      picture: i === 4 ? null : keepPicture(c.id, await copyPicture(c.pictures[0]!)),
      aspect: c.displays[0]!.width / c.displays[0]!.height,
      lastConnected: Date.now() - (i + 1) * 37 * MINUTE,
      pinned: false,
      hasPassword: c.authMode === 'permanent-password',
    })
  }
  useComputers.setState({ computers: list })
}
setTimeout(() => void seed(), 0)

export const RemoteEngine = engine as unknown as typeof NativeEngine
