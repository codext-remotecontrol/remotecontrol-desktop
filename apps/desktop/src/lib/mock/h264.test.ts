import { describe, expect, it } from 'vitest'
import {
  BitWriter,
  H264TestEncoder,
  LOG2_MAX_FRAME_NUM,
  createI420,
  rgbaToI420,
  splitNals,
  writeNal,
  type I420,
} from './h264'

class BitReader {
  pos = 0
  constructor(private readonly data: Uint8Array) {}

  bit(): number {
    const b = ((this.data[this.pos >> 3] ?? 0) >> (7 - (this.pos & 7))) & 1
    this.pos++
    return b
  }

  bits(n: number): number {
    let v = 0
    for (let i = 0; i < n; i++) v = v * 2 + this.bit()
    return v
  }

  ue(): number {
    let zeros = 0
    while (this.bit() === 0) zeros++
    return 2 ** zeros - 1 + this.bits(zeros)
  }

  se(): number {
    const k = this.ue()
    return k % 2 === 1 ? (k + 1) / 2 : k === 0 ? 0 : -(k / 2)
  }

  skipAlignment(): void {
    while (this.pos % 8 !== 0) expect(this.bit()).toBe(0)
  }
}

function unescape(nal: Uint8Array): Uint8Array {
  const out: number[] = []
  let zeros = 0
  for (const b of nal) {
    if (zeros >= 2 && b === 3) {
      zeros = 0
      continue
    }
    zeros = b === 0 ? zeros + 1 : 0
    out.push(b)
  }
  return Uint8Array.from(out)
}

function testFrame(w: number, h: number, t: number): I420 {
  const f = createI420(w, h)
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) f.y[y * w + x] = 16 + ((x + y + t) % 200)
  }
  f.u.forEach((_, i) => (f.u[i] = 16 + (i % 224)))
  return f
}

const nalTypes = (data: Uint8Array) => splitNals(data).map((n) => (n[0] ?? 0) & 0x1f)

describe('h264 test encoder', () => {
  it('writes exp-golomb codes', () => {
    const unsigned = [0, 1, 2, 3, 7, 8, 255, 4096, 100_000]
    const signed = [0, 1, -1, 2, -2, 26, -26]
    const w = new BitWriter()
    unsigned.forEach((v) => w.ue(v))
    signed.forEach((v) => w.se(v))
    w.trailingBits()
    const r = new BitReader(w.finish())
    for (const v of unsigned) expect(r.ue()).toBe(v)
    for (const v of signed) expect(r.se()).toBe(v)

    const small = new BitWriter()
    for (const v of [0, 1, 2, 3]) small.ue(v)
    expect(small.lengthBits).toBe(1 + 3 + 3 + 5)
    expect([...small.finish()]).toEqual([0b1010_0110, 0b0100_0000])
  })

  it('inserts emulation prevention bytes', () => {
    const rbsp = Uint8Array.from([0, 0, 0, 0, 0, 1, 0, 0, 2, 0, 0, 3, 0, 0, 4, 0x80])
    const out = writeNal(0x65, rbsp)
    expect([...out]).toEqual([0, 0, 0, 1, 0x65, 0, 0, 3, 0, 0, 3, 0, 1, 0, 0, 3, 2, 0, 0, 3, 3, 0, 0, 4, 0x80])
    const nals = splitNals(out)
    expect(nals).toHaveLength(1)
    expect([...unescape(nals[0].subarray(1))]).toEqual([...rbsp])
  })

  it('describes the picture in the SPS', () => {
    const enc = new H264TestEncoder(1920, 1080)
    expect(enc.codec).toBe('avc1.42C02A')
    const r = new BitReader(enc.sps())
    expect(r.bits(8)).toBe(66)
    expect(r.bits(8)).toBe(0xc0)
    expect(r.bits(8)).toBe(42)
    expect(r.ue()).toBe(0)
    expect(r.ue()).toBe(LOG2_MAX_FRAME_NUM - 4)
    expect(r.ue()).toBe(2)
    expect(r.ue()).toBe(1)
    expect(r.bit()).toBe(0)
    expect(r.ue()).toBe(119)
    expect(r.ue()).toBe(67)
    expect([r.bit(), r.bit(), r.bit()]).toEqual([1, 1, 1])
    expect([r.ue(), r.ue(), r.ue(), r.ue()]).toEqual([0, 0, 0, 4])
    expect(r.bit()).toBe(1)

    const r2 = new BitReader(new H264TestEncoder(1280, 800).sps())
    r2.bits(24)
    for (let i = 0; i < 4; i++) r2.ue()
    r2.bit()
    expect([r2.ue(), r2.ue()]).toEqual([79, 49])
    r2.bits(2)
    expect(r2.bit()).toBe(0)
  })

  it('starts with an IDR of I_PCM macroblocks', () => {
    const enc = new H264TestEncoder(64, 40)
    const f = testFrame(64, 40, 0)
    const out = enc.encode(f)
    expect(out?.key).toBe(true)
    if (!out) return
    expect([...out.data.subarray(0, 4)]).toEqual([0, 0, 0, 1])
    expect(nalTypes(out.data)).toEqual([7, 8, 5])
    const idr = splitNals(out.data)[2]
    expect(idr[0] >> 5).toBe(3)
    const slice = unescape(idr.subarray(1))
    const r = new BitReader(slice)
    expect([r.ue(), r.ue(), r.ue()]).toEqual([0, 7, 0])
    expect(r.bits(LOG2_MAX_FRAME_NUM)).toBe(0)
    expect(r.ue()).toBe(0)
    expect([r.bit(), r.bit()]).toEqual([0, 0])
    expect(r.se()).toBe(0)
    expect(r.ue()).toBe(1)
    expect(r.ue()).toBe(25)
    r.skipAlignment()
    const first = r.pos / 8
    expect([...slice.subarray(first, first + 16)]).toEqual([...f.y.subarray(0, 16)])
    expect(slice.length).toBeGreaterThanOrEqual(12 * 384)
    expect(slice[slice.length - 1]).toBe(0x80)
  })

  it('skips unchanged macroblocks in P frames', () => {
    const enc = new H264TestEncoder(64, 48)
    const f = testFrame(64, 48, 0)
    enc.encode(f)
    expect(enc.encode(f)).toBeNull()
    f.y[20 * 64 + 40] = 200
    const p = enc.encode(f)
    expect(p?.key).toBe(false)
    if (!p) return
    const nals = splitNals(p.data)
    expect(nals).toHaveLength(1)
    expect(nals[0][0]).toBe(0x41)
    const r = new BitReader(unescape(nals[0].subarray(1)))
    expect([r.ue(), r.ue(), r.ue()]).toEqual([0, 5, 0])
    expect(r.bits(LOG2_MAX_FRAME_NUM)).toBe(1)
    expect([r.bit(), r.bit(), r.bit()]).toEqual([0, 0, 0])
    expect(r.se()).toBe(0)
    expect(r.ue()).toBe(1)
    expect(r.ue()).toBe(6)
    expect(r.ue()).toBe(30)
    r.skipAlignment()
    r.pos += 384 * 8
    expect(r.ue()).toBe(5)
    expect(r.bit()).toBe(1)

    const forced = enc.encode(f, true)
    expect(forced?.key).toBe(true)
    if (forced) expect(nalTypes(forced.data)).toEqual([7, 8, 5])
  })

  it('restarts with a key frame when the size changes', () => {
    const enc = new H264TestEncoder(32, 32)
    enc.encode(testFrame(32, 32, 0))
    const out = enc.encode(testFrame(48, 32, 0))
    expect(out?.key).toBe(true)
    expect(enc.width).toBe(48)
  })

  it('never writes zero PCM samples', () => {
    const enc = new H264TestEncoder(32, 32)
    const f = createI420(32, 32)
    f.y.fill(0)
    f.u.fill(0)
    f.v.fill(0)
    const out = enc.encode(f, true)
    expect(out && splitNals(out.data)).toHaveLength(3)
  })

  it('converts RGBA to BT.601 limited range', () => {
    const px = (r: number, g: number, b: number) => Uint8ClampedArray.from([r, g, b, 255])
    const white = rgbaToI420(px(255, 255, 255), 1, 1)
    expect([white.y[0], white.u[0], white.v[0]]).toEqual([235, 128, 128])
    const black = rgbaToI420(px(0, 0, 0), 1, 1)
    expect([black.y[0], black.u[0], black.v[0]]).toEqual([16, 128, 128])
    const red = rgbaToI420(px(255, 0, 0), 1, 1)
    expect([red.y[0], red.u[0], red.v[0]]).toEqual([82, 90, 240])

    const odd = new Uint8ClampedArray(3 * 3 * 4).fill(255)
    const img = rgbaToI420(odd, 3, 3)
    expect([img.y.length, img.u.length, img.v.length]).toEqual([9, 4, 4])
    expect([...img.u]).toEqual([128, 128, 128, 128])
  })
})
