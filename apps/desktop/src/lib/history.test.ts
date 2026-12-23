import { describe, expect, it } from 'vitest'
import { endReasonKey, filterHistory, formatSpan, historyLine, historyState, sessionDuration } from './history'
import { translate } from './i18n'
import type { HistoryEntry } from './types'

const MIN = 60_000

const entry = (extra: Partial<HistoryEntry>): HistoryEntry => ({
  id: 's',
  direction: 'outgoing',
  deviceId: '318204576',
  name: 'Studio iMac',
  os: 'macos',
  knownDevice: false,
  fingerprint: null,
  authMode: 'permanent-password',
  startedAt: 1_000_000,
  endedAt: 1_000_000 + 25 * MIN,
  outcome: 'connected',
  endReason: 'closed-by-me',
  ...extra,
})

const en = (key: Parameters<typeof translate>[1], vars?: Record<string, string | number>) => translate('en', key, vars)
const de = (key: Parameters<typeof translate>[1], vars?: Record<string, string | number>) => translate('de', key, vars)

describe('history', () => {
  it('filters by direction', () => {
    const list = [entry({ id: 'a' }), entry({ id: 'b', direction: 'incoming' }), entry({ id: 'c' })]
    expect(filterHistory(list, 'all')).toHaveLength(3)
    expect(filterHistory(list, 'incoming').map((e) => e.id)).toEqual(['b'])
    expect(filterHistory(list, 'outgoing').map((e) => e.id)).toEqual(['a', 'c'])
  })

  it('tells what happened', () => {
    expect(historyState(entry({}))).toBe('ended')
    expect(historyState(entry({ endedAt: null, endReason: null }))).toBe('active')
    expect(historyState(entry({ endedAt: null, endReason: null, outcome: null }))).toBe('active')
    expect(historyState(entry({ outcome: 'wrong-password', endReason: null }))).toBe('failed')
    expect(historyState(entry({ endedAt: null, endReason: 'interrupted' }))).toBe('interrupted')
    expect(historyState(entry({ endedAt: null, outcome: null, endReason: 'interrupted' }))).toBe('interrupted')
  })

  it('measures connected sessions only', () => {
    expect(sessionDuration(entry({}))).toBe(25 * MIN)
    expect(sessionDuration(entry({ outcome: 'denied', endReason: null }))).toBeNull()
    expect(sessionDuration(entry({ endedAt: null, endReason: null }), 1_000_000 + 3 * MIN)).toBe(3 * MIN)
    expect(sessionDuration(entry({ endedAt: null, endReason: 'interrupted' }))).toBeNull()
  })

  it('formats spans', () => {
    expect(formatSpan(20_000, 'en')).toBe('< 1 min')
    expect(formatSpan(12 * MIN + 59_000, 'en')).toBe('12 min')
    expect(formatSpan(65 * MIN, 'en')).toBe('1 hr 5 min')
    expect(formatSpan(120 * MIN, 'en')).toBe('2 hr')
    expect(formatSpan(65 * MIN, 'de')).toBe('1 Std. 5 Min.')
  })

  it('names end reasons from this computer’s point of view', () => {
    expect(endReasonKey(entry({ direction: 'incoming', endReason: 'closed-by-host' }))).toBe('history.end.here')
    expect(endReasonKey(entry({ direction: 'outgoing', endReason: 'closed-by-host' }))).toBe('history.end.byOther')
    expect(endReasonKey(entry({ direction: 'incoming', endReason: 'closed-by-viewer' }))).toBe('history.end.byOther')
    expect(endReasonKey(entry({ endReason: 'closed-by-me' }))).toBe('history.end.byYou')
    expect(endReasonKey(entry({ endReason: 'network' }))).toBe('history.end.network')
    expect(endReasonKey(entry({ direction: 'incoming', endReason: 'handover' }))).toBe('history.end.handover')
    expect(endReasonKey(entry({ endReason: 'something-new' }))).toBe('history.end.ended')
  })

  it('builds the row line', () => {
    expect(historyLine(entry({}), en, 'en')).toEqual({
      parts: ['318 204 576', '25 min', 'Permanent password'],
      tone: 'normal',
    })
    expect(historyLine(entry({ outcome: 'wrong-password', endReason: null }), de, 'de')).toEqual({
      parts: ['318 204 576', 'Falsches Passwort'],
      tone: 'failed',
    })
    expect(
      historyLine(
        entry({ direction: 'incoming', deviceId: null, authMode: 'approved', endedAt: null, endReason: null }),
        en,
        'en',
      ),
    ).toEqual({ parts: ['In progress'], tone: 'active' })
    expect(historyLine(entry({ endedAt: null, endReason: 'interrupted' }), en, 'en').parts).toEqual([
      '318 204 576',
      'Interrupted',
    ])
    expect(
      historyLine(entry({ name: '731 204 581', deviceId: '731204581', outcome: 'denied', endReason: null }), en, 'en')
        .parts,
    ).toEqual(['Declined'])
  })
})
