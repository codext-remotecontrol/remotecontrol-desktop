import { describe, expect, it } from 'vitest'
import { JITTER_BUFFER_S, scheduleNext, type Schedule } from './schedule'

describe('audio jitter buffer', () => {
  it('starts 60 ms ahead and queues chunks back to back', () => {
    const s: Schedule = { next: 0, started: false }
    expect(scheduleNext(s, 1, 0.02)).toBeCloseTo(1 + JITTER_BUFFER_S)
    expect(scheduleNext(s, 1.005, 0.02)).toBeCloseTo(1.08)
    expect(scheduleNext(s, 1.01, 0.02)).toBeCloseTo(1.1)
  })

  it('restarts the buffer after an underrun', () => {
    const s: Schedule = { next: 0, started: false }
    scheduleNext(s, 1, 0.02)
    expect(scheduleNext(s, 2, 0.02)).toBeCloseTo(2 + JITTER_BUFFER_S)
  })

  it('drops accumulated latency', () => {
    const s: Schedule = { next: 0, started: false }
    let t = 0
    for (let i = 0; i < 40; i++) t = scheduleNext(s, 1, 0.02)
    expect(t - 1).toBeLessThanOrEqual(0.26)
  })
})
