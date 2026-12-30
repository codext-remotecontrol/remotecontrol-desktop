import { describe, expect, it } from 'vitest'
import { keepAwakeNote } from './keep-awake'
import type { KeepAwake } from './types'

const note = (state: KeepAwake['state'], on = true, error?: string) =>
  keepAwakeNote({ state, hasLid: true, error }, on, (key, vars) => [key, vars?.message].filter(Boolean).join(' '))

describe('keepAwakeNote', () => {
  it('is quiet when it works', () => {
    expect(note('on')).toBeUndefined()
    expect(note('off', false)).toBeUndefined()
  })

  it('says what is in the way', () => {
    expect(note('low-battery')).toBe('awake.lowBattery')
    expect(note('lid-sleeps')).toBe('awake.lidSleeps')
  })

  it('says when the computer can not be let go', () => {
    expect(note('failed', false, 'refused')).toBe('awake.failed refused')
  })

  it('does not warn while it is being turned off', () => {
    expect(note('lid-sleeps', false)).toBeUndefined()
  })
})
