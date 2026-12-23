import { describe, expect, test } from 'bun:test'

import type { FileTransfer, HostInfo, SessionEvent } from '@/engine/types'

import { overlayFor, reconnectsOnReturn } from './covering'
import { INITIAL, reduceSession, type SessionState } from './state'

const host: HostInfo = {
  name: 'Studio',
  os: 'macos',
  hostname: 'studio.local',
  displays: [],
  activeDisplay: 1,
  permissions: { control: true, clipboard: true, files: true, audio: true },
  authMode: 'permanent-password',
  fingerprint: 'AAAA BBBB',
  features: [],
}

const run = (events: SessionEvent[], from: SessionState = INITIAL) => events.reduce(reduceSession, from)
const transfer = (id: number, transferred: number): FileTransfer => ({
  id,
  name: `${id}.txt`,
  size: 10,
  transferred,
  direction: 'download',
  status: 'active',
})

describe('session state', () => {
  test('connects', () => {
    const s = run([
      { type: 'status', status: 'handshaking' },
      { type: 'host', ...host },
      { type: 'status', status: 'connected' },
      { type: 'video-config', display: 2, width: 1600, height: 1000, codec: 'h264' },
    ])
    expect(s.everConnected).toBe(true)
    expect(s.display).toBe(2)
    expect(s.aspect).toBe(1.6)
    expect(s.permissions).toEqual(host.permissions)
  })

  test('forgets old numbers and codes when the status changes', () => {
    const s = run([
      { type: 'status', status: 'awaiting-approval', sas: '123456' },
      { type: 'status', status: 'connected' },
      { type: 'stats', fps: 60, kbps: 1, rttMs: 4, path: 'lan', encoder: 'x' },
      { type: 'status', status: 'reconnecting' },
    ])
    expect(s.sas).toBeNull()
    expect(s.stats).toBeNull()
  })

  test('updates transfers in place, newest first', () => {
    const s = run([
      { type: 'file', transfer: transfer(1, 0) },
      { type: 'file', transfer: transfer(2, 0) },
      { type: 'file', transfer: transfer(1, 5) },
    ])
    expect(s.transfers.map((t) => [t.id, t.transferred])).toEqual([
      [2, 0],
      [1, 5],
    ])
  })

  test('counts messages of the other side', () => {
    const s = run([
      { type: 'chat', from: 'peer', text: 'Hi', ts: 1 },
      { type: 'chat', from: 'me', text: 'Hello', ts: 2 },
    ])
    expect(s.chat).toHaveLength(2)
    expect(s.unread).toBe(1)
  })
})

const overlay = (s: SessionState, picture: { hasPicture?: boolean; seen?: boolean } = {}) =>
  overlayFor({ ...s, hasPicture: false, seen: false, ...picture })

describe('overlay', () => {
  test('keeps the last picture while reconnecting', () => {
    const s = run([
      { type: 'status', status: 'connected' },
      { type: 'status', status: 'reconnecting' },
    ])
    expect(overlay(s, { hasPicture: true, seen: true })).toEqual({ kind: 'pill', reason: 'reconnecting' })
    expect(overlay(s)).toEqual({ kind: 'connecting' })
  })

  test('is gone with the first picture', () => {
    const s = run([{ type: 'status', status: 'connected' }])
    expect(overlay(s).kind).toBe('connecting')
    expect(overlay(s, { seen: true }).kind).toBe('pill')
    expect(overlay(s, { hasPicture: true, seen: true }).kind).toBe('none')
  })

  test('tells a wrong password from a missing one', () => {
    const closed = (code: 'wrong-password' | 'password-required') => run([{ type: 'status', status: 'closed', code }])
    expect(overlay(closed('wrong-password'))).toEqual({ kind: 'password', wrong: true })
    expect(overlay(closed('password-required'))).toEqual({ kind: 'password', wrong: false })
  })

  test('numbers the prompts for the code', () => {
    const s = run([
      { type: 'status', status: 'awaiting-code' },
      { type: 'status', status: 'awaiting-code', reason: 'wrong-code' },
    ])
    expect(overlay(s)).toEqual({ kind: 'code', wrong: true, prompt: 2 })
  })

  test('offers no retry where it cannot help', () => {
    const closed = (code: 'locked-out' | 'offline') => run([{ type: 'status', status: 'closed', code }])
    expect(overlay(closed('locked-out'))).toMatchObject({ canRetry: false })
    expect(overlay(closed('offline'))).toMatchObject({ canRetry: true })
  })

  test('explains what the computer says in words', () => {
    const closed = (reason: string) => run([{ type: 'status', status: 'closed', code: 'closed-by-host', reason }])
    expect(overlay(closed('Nobody is logged in there to approve this device.'))).toMatchObject({ code: 'nobody-there' })
    expect(overlay(closed('This computer is busy with other requests.'))).toMatchObject({ code: 'busy' })
    expect(overlay(closed('Too many wrong codes or passwords. Try again in 5 min.'))).toMatchObject({ canRetry: false })
    expect(overlay(closed('the other side ended the session'))).toMatchObject({ code: 'closed-by-host' })
  })

  test('reconnects on return only after a lost connection', () => {
    const lost = run([
      { type: 'status', status: 'connected' },
      { type: 'status', status: 'closed', code: 'network' },
    ])
    expect(reconnectsOnReturn(lost)).toBe(true)
    const ended = run([{ type: 'status', status: 'closed', code: 'closed-by-host' }], lost)
    expect(reconnectsOnReturn(ended)).toBe(false)
    expect(reconnectsOnReturn(run([{ type: 'status', status: 'closed', code: 'network' }]))).toBe(false)
  })
})
