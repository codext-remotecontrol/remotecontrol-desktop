import { describe, expect, it } from 'vitest'
import { Samples } from './samples'

describe('Samples', () => {
  it('reports median and 95th percentile, then starts over', () => {
    const s = new Samples()
    for (let i = 100; i >= 1; i--) s.add(i)
    expect(s.take()).toEqual({ p50: 51, p95: 96, n: 100 })
    expect(s.take()).toBeNull()
  })
})
