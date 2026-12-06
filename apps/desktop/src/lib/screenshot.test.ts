import { describe, expect, it } from 'vitest'
import { bytesToBase64 } from './screenshot'

describe('bytesToBase64', () => {
  it('matches the standard encoding, also across chunk borders', () => {
    expect(bytesToBase64(new Uint8Array([]))).toBe('')
    expect(bytesToBase64(new Uint8Array([0x89, 0x50, 0x4e, 0x47]))).toBe('iVBORw==')
    const big = new Uint8Array(100_003).map((_, i) => (i * 7919) % 256)
    expect(bytesToBase64(big)).toBe(Buffer.from(big).toString('base64'))
  })
})
