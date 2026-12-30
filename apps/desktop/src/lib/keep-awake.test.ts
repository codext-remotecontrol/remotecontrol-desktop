import { describe, expect, it } from 'vitest'
import { keepAwakeNote } from './keep-awake'
import type { KeepAwake, Os } from './types'

const note = (state: KeepAwake['state'], { on = true, os = 'macos' as Os, hasLid = true, error = '' } = {}) =>
  keepAwakeNote({ keepAwake: { state, hasLid, error }, os }, on, (key, vars) =>
    [key, vars?.message].filter(Boolean).join(' '),
  )

describe('keepAwakeNote', () => {
  it('is quiet when it works', () => {
    expect(note('on')).toBeUndefined()
    expect(note('off', { on: false })).toBeUndefined()
    expect(note('on', { os: 'windows', hasLid: false })).toBeUndefined()
  })

  it('says what is in the way', () => {
    expect(note('low-battery')).toEqual({ tone: 'warning', text: 'awake.lowBattery' })
    expect(note('lid-sleeps')).toEqual({ tone: 'warning', text: 'awake.lidSleeps' })
  })

  it('says when the computer can not be let go', () => {
    expect(note('failed', { on: false, error: 'refused' })?.text).toBe('awake.failed refused')
  })

  it('says that closing the lid does not lock any more', () => {
    expect(note('on', { os: 'windows' })).toEqual({ tone: 'info', text: 'awake.noLock' })
    expect(note('off', { os: 'windows', on: false })).toBeUndefined()
  })
})
