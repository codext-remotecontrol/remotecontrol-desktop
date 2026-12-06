import { describe, expect, it } from 'vitest'
import { formatDuration } from './format'
import { fileName, recordingElapsed, recordingOutcome, revealLabelKey } from './recording'
import { translate } from './i18n'
import type { RecordingEvent } from './types'

const rec = (o: Partial<RecordingEvent>): RecordingEvent => ({
  type: 'recording',
  active: true,
  path: null,
  startedAt: 1_000_000,
  durationMs: 0,
  bytes: 0,
  error: null,
  ...o,
})

describe('recording', () => {
  it('counts the time since the start', () => {
    expect(recordingElapsed(rec({}), 1_042_400)).toBe(42_400)
    expect(formatDuration(recordingElapsed(rec({}), 1_042_400))).toBe('00:42')
    expect(formatDuration(recordingElapsed(rec({}), 1_000_000 + 3_725_000))).toBe('1:02:05')
    // The clock of this computer may step back a little.
    expect(recordingElapsed(rec({}), 999_000)).toBe(0)
  })

  it('takes the file name of any path', () => {
    expect(fileName('/Users/anna/Movies/RemoteControl/RemoteControl - Mac - 2026-12-06 14.03.mp4')).toBe(
      'RemoteControl - Mac - 2026-12-06 14.03.mp4',
    )
    expect(fileName('C:\\Users\\anna\\Videos\\RemoteControl\\a (2).mp4')).toBe('a (2).mp4')
    expect(fileName('a.mp4')).toBe('a.mp4')
  })

  it('reports a saved file once, and errors', () => {
    const path = '/m/RemoteControl - Mac - 2026-12-06 14.03.mp4'
    const running = rec({ path })
    expect(recordingOutcome(undefined, rec({}))).toBeNull()
    expect(recordingOutcome(rec({}), running)).toBeNull()
    expect(recordingOutcome(running, rec({ active: false, path }))).toEqual({
      kind: 'saved',
      path,
      name: 'RemoteControl - Mac - 2026-12-06 14.03.mp4',
    })
    // Repeated (a window that attached again) or nothing written: nothing to say.
    expect(recordingOutcome(rec({ active: false, path }), rec({ active: false, path }))).toBeNull()
    expect(recordingOutcome(rec({}), rec({ active: false }))).toBeNull()

    const failed = rec({ active: false, path, error: 'disk full' })
    expect(recordingOutcome(running, failed)).toEqual({ kind: 'failed', message: 'disk full' })
    expect(recordingOutcome(undefined, failed)).toEqual({ kind: 'failed', message: 'disk full' })
    expect(recordingOutcome(failed, failed)).toBeNull()
  })

  it('names the file manager of each system', () => {
    expect(translate('en', revealLabelKey('macos'))).toBe('Show in Finder')
    expect(translate('en', revealLabelKey('windows'))).toBe('Show in Explorer')
    expect(translate('de', revealLabelKey('linux'))).toBe('Im Ordner zeigen')
  })
})
