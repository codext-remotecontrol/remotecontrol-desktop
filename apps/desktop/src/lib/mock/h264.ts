// Lossless H.264 (Annex B) encoder for synthetic pictures: Constrained Baseline, CAVLC, I_PCM key frames and
// P frames that skip unchanged macroblocks. Mirrors src-tauri/src/h264.rs byte for byte.

export type I420 = { width: number; height: number; y: Uint8Array; u: Uint8Array; v: Uint8Array }

export const LOG2_MAX_FRAME_NUM = 8

const NAL_SPS = 0x67
const NAL_PPS = 0x68
const NAL_IDR = 0x65
const NAL_P = 0x41

const SLICE_P = 5
const SLICE_I = 7
const MB_I_PCM_IN_I = 25
const MB_I_PCM_IN_P = 30

export function chromaSize(width: number, height: number): [number, number] {
  return [Math.ceil(width / 2), Math.ceil(height / 2)]
}

export function createI420(width: number, height: number): I420 {
  const [cw, ch] = chromaSize(width, height)
  return {
    width,
    height,
    y: new Uint8Array(width * height).fill(16),
    u: new Uint8Array(cw * ch).fill(128),
    v: new Uint8Array(cw * ch).fill(128),
  }
}

export class BitWriter {
  private buf: Uint8Array
  private len = 0
  private acc = 0
  private used = 0

  constructor(capacity = 64) {
    this.buf = new Uint8Array(Math.max(16, capacity))
  }

  private ensure(extra: number): void {
    const need = this.len + extra
    if (need <= this.buf.length) return
    let size = this.buf.length * 2
    while (size < need) size *= 2
    const next = new Uint8Array(size)
    next.set(this.buf.subarray(0, this.len))
    this.buf = next
  }

  bit(on: boolean | number): void {
    this.acc = ((this.acc << 1) | (on ? 1 : 0)) & 0xff
    this.used++
    if (this.used === 8) {
      this.ensure(1)
      this.buf[this.len++] = this.acc
      this.acc = 0
      this.used = 0
    }
  }

  bits(count: number, value: number): void {
    for (let i = count - 1; i >= 0; i--) {
      this.bit(i < 31 ? (value >>> i) & 1 : Math.floor(value / 2 ** i) % 2)
    }
  }

  ue(value: number): void {
    const x = value + 1
    const len = 32 - Math.clz32(x)
    this.bits(len - 1, 0)
    this.bits(len, x)
  }

  se(value: number): void {
    this.ue(value > 0 ? 2 * value - 1 : -2 * value)
  }

  get aligned(): boolean {
    return this.used === 0
  }

  get lengthBits(): number {
    return this.len * 8 + this.used
  }

  alignZero(): void {
    while (this.used !== 0) this.bit(0)
  }

  trailingBits(): void {
    this.bit(1)
    this.alignZero()
  }

  bytes(data: Uint8Array): void {
    this.ensure(data.length)
    this.buf.set(data, this.len)
    this.len += data.length
  }

  // Reserves `count` whole bytes (writer must be aligned) and returns the buffer and the offset to fill.
  reserve(count: number): { buf: Uint8Array; offset: number } {
    this.ensure(count)
    const offset = this.len
    this.len += count
    return { buf: this.buf, offset }
  }

  finish(): Uint8Array {
    this.alignZero()
    return this.buf.slice(0, this.len)
  }
}

// One NAL unit with a 4-byte start code and emulation prevention bytes.
export function writeNal(header: number, rbsp: Uint8Array): Uint8Array {
  let inserts = 0
  let zeros = 0
  for (let i = 0; i < rbsp.length; i++) {
    const b = rbsp[i]
    if (zeros >= 2 && b <= 3) {
      inserts++
      zeros = 0
    }
    zeros = b === 0 ? zeros + 1 : 0
  }
  const out = new Uint8Array(5 + rbsp.length + inserts)
  out[3] = 1
  out[4] = header
  let o = 5
  zeros = 0
  for (let i = 0; i < rbsp.length; i++) {
    const b = rbsp[i]
    if (zeros >= 2 && b <= 3) {
      out[o++] = 3
      zeros = 0
    }
    out[o++] = b
    zeros = b === 0 ? zeros + 1 : 0
  }
  return out
}

// NAL payloads (header byte included, emulation prevention kept) of an Annex B stream.
export function splitNals(stream: Uint8Array): Uint8Array[] {
  const starts: [number, number][] = []
  let i = 0
  while (i + 3 <= stream.length) {
    if (stream[i] === 0 && stream[i + 1] === 0 && stream[i + 2] === 1) {
      starts.push([i, i + 3])
      i += 3
    } else {
      i++
    }
  }
  return starts.map(([, body], k) => {
    let end = k + 1 < starts.length ? starts[k + 1][0] : stream.length
    while (end > body && stream[end - 1] === 0) end--
    return stream.subarray(body, end)
  })
}

export function levelFor(mbs: number): number {
  if (mbs <= 8704) return 42
  if (mbs <= 22080) return 50
  if (mbs <= 36864) return 51
  return 60
}

export class H264TestEncoder {
  private w = 0
  private h = 0
  private mbW = 0
  private mbH = 0
  private prev: I420 | null = null
  private frameNum = 0
  private idrPicId = 0

  constructor(width: number, height: number) {
    this.reset(width, height)
  }

  private reset(width: number, height: number): void {
    this.w = Math.max(2, width)
    this.h = Math.max(2, height)
    this.mbW = Math.ceil(this.w / 16)
    this.mbH = Math.ceil(this.h / 16)
    this.prev = null
    this.frameNum = 0
    this.idrPicId = 0
  }

  get width(): number {
    return this.w
  }

  get height(): number {
    return this.h
  }

  get level(): number {
    return levelFor(this.mbW * this.mbH)
  }

  get codec(): string {
    return `avc1.42C0${this.level.toString(16).toUpperCase().padStart(2, '0')}`
  }

  sps(): Uint8Array {
    const w = new BitWriter(64)
    w.bits(8, 66)
    w.bits(8, 0b1100_0000)
    w.bits(8, this.level)
    w.ue(0)
    w.ue(LOG2_MAX_FRAME_NUM - 4)
    w.ue(2)
    w.ue(1)
    w.bit(0)
    w.ue(this.mbW - 1)
    w.ue(this.mbH - 1)
    w.bit(1)
    w.bit(1)
    const cropRight = (this.mbW * 16 - this.w) >> 1
    const cropBottom = (this.mbH * 16 - this.h) >> 1
    const cropping = cropRight > 0 || cropBottom > 0
    w.bit(cropping)
    if (cropping) {
      w.ue(0)
      w.ue(cropRight)
      w.ue(0)
      w.ue(cropBottom)
    }
    w.bit(1)
    w.bit(1)
    w.bits(8, 1)
    w.bit(0)
    w.bit(1)
    w.bits(3, 5)
    w.bit(0)
    w.bit(1)
    w.bits(8, 1)
    w.bits(8, 1)
    w.bits(8, 6)
    for (let i = 0; i < 5; i++) w.bit(0)
    w.bit(1)
    w.bit(1)
    w.ue(0)
    w.ue(0)
    w.ue(16)
    w.ue(16)
    w.ue(0)
    w.ue(1)
    w.trailingBits()
    return w.finish()
  }

  pps(): Uint8Array {
    const w = new BitWriter(16)
    w.ue(0)
    w.ue(0)
    w.bit(0)
    w.bit(0)
    w.ue(0)
    w.ue(0)
    w.ue(0)
    w.bit(0)
    w.bits(2, 0)
    w.se(0)
    w.se(0)
    w.se(0)
    w.bit(1)
    w.bit(0)
    w.bit(0)
    w.trailingBits()
    return w.finish()
  }

  // Encodes one picture; null when nothing changed and no key frame was requested.
  encode(frame: I420, forceKey = false): { data: Uint8Array; key: boolean } | null {
    if (frame.width !== this.w || frame.height !== this.h) this.reset(frame.width, frame.height)
    const prev = this.prev
    const key = forceKey || prev === null
    let changed: Uint8Array | null = null
    let coded = this.mbW * this.mbH
    if (!key && prev !== null) {
      changed = this.changedMacroblocks(prev, frame)
      coded = 0
      for (let i = 0; i < changed.length; i++) coded += changed[i]
      if (coded === 0) return null
    }

    const w = new BitWriter(coded * 388 + 32)
    w.ue(0)
    w.ue(key ? SLICE_I : SLICE_P)
    w.ue(0)
    const frameNum = key ? 0 : this.frameNum
    w.bits(LOG2_MAX_FRAME_NUM, frameNum)
    if (key) {
      w.ue(this.idrPicId)
      w.bit(0)
      w.bit(0)
    } else {
      w.bit(0)
      w.bit(0)
      w.bit(0)
    }
    w.se(0)
    w.ue(1)

    if (changed === null) {
      for (let my = 0; my < this.mbH; my++) {
        for (let mx = 0; mx < this.mbW; mx++) {
          w.ue(MB_I_PCM_IN_I)
          w.alignZero()
          this.pcmSamples(frame, mx, my, w)
        }
      }
    } else {
      let skip = 0
      for (let addr = 0; addr < changed.length; addr++) {
        if (changed[addr] === 0) {
          skip++
          continue
        }
        w.ue(skip)
        skip = 0
        w.ue(MB_I_PCM_IN_P)
        w.alignZero()
        this.pcmSamples(frame, addr % this.mbW, Math.floor(addr / this.mbW), w)
      }
      if (skip > 0) w.ue(skip)
    }
    w.trailingBits()
    const slice = writeNal(key ? NAL_IDR : NAL_P, w.finish())

    let data = slice
    if (key) {
      const sps = writeNal(NAL_SPS, this.sps())
      const pps = writeNal(NAL_PPS, this.pps())
      data = new Uint8Array(sps.length + pps.length + slice.length)
      data.set(sps, 0)
      data.set(pps, sps.length)
      data.set(slice, sps.length + pps.length)
    }

    this.frameNum = (frameNum + 1) % (1 << LOG2_MAX_FRAME_NUM)
    if (key) this.idrPicId = (this.idrPicId + 1) % 65536
    if (prev === null) {
      this.prev = {
        width: frame.width,
        height: frame.height,
        y: frame.y.slice(),
        u: frame.u.slice(),
        v: frame.v.slice(),
      }
    } else {
      prev.y.set(frame.y)
      prev.u.set(frame.u)
      prev.v.set(frame.v)
    }
    return { data, key }
  }

  private changedMacroblocks(prev: I420, cur: I420): Uint8Array {
    const changed = new Uint8Array(this.mbW * this.mbH)
    const { w, h } = this
    const [cw, ch] = chromaSize(w, h)
    const py = prev.y
    const cy = cur.y
    const pu = prev.u
    const cu = cur.u
    const pv = prev.v
    const cv = cur.v
    for (let my = 0; my < this.mbH; my++) {
      const y0 = my * 16
      const y1 = Math.min(y0 + 16, h)
      const c0 = my * 8
      const c1 = Math.min(c0 + 8, ch)
      for (let mx = 0; mx < this.mbW; mx++) {
        const x0 = mx * 16
        const x1 = Math.min(x0 + 16, w)
        let diff = false
        for (let y = y0; y < y1 && !diff; y++) {
          const row = y * w
          for (let i = row + x0, end = row + x1; i < end; i++) {
            if (cy[i] !== py[i]) {
              diff = true
              break
            }
          }
        }
        if (!diff) {
          const cx0 = mx * 8
          const cx1 = Math.min(cx0 + 8, cw)
          for (let y = c0; y < c1 && !diff; y++) {
            const row = y * cw
            for (let i = row + cx0, end = row + cx1; i < end; i++) {
              if (cu[i] !== pu[i] || cv[i] !== pv[i]) {
                diff = true
                break
              }
            }
          }
        }
        if (diff) changed[my * this.mbW + mx] = 1
      }
    }
    return changed
  }

  private pcmSamples(frame: I420, mx: number, my: number, w: BitWriter): void {
    const { buf, offset } = w.reserve(384)
    let o = offset
    const fw = frame.width
    const fh = frame.height
    const [cw, ch] = chromaSize(fw, fh)
    const lx = mx * 16
    const ly = my * 16
    const ys = frame.y
    if (lx + 16 <= fw && ly + 16 <= fh) {
      for (let row = 0; row < 16; row++) {
        const base = (ly + row) * fw + lx
        for (let i = base; i < base + 16; i++) {
          const s = ys[i]
          buf[o++] = s === 0 ? 1 : s
        }
      }
    } else {
      for (let row = 0; row < 16; row++) {
        const base = Math.min(ly + row, fh - 1) * fw
        for (let col = 0; col < 16; col++) {
          const s = ys[base + Math.min(lx + col, fw - 1)]
          buf[o++] = s === 0 ? 1 : s
        }
      }
    }
    const cx = mx * 8
    const cyy = my * 8
    const inside = cx + 8 <= cw && cyy + 8 <= ch
    for (const plane of [frame.u, frame.v]) {
      for (let row = 0; row < 8; row++) {
        const base = Math.min(cyy + row, ch - 1) * cw
        if (inside) {
          for (let i = base + cx; i < base + cx + 8; i++) {
            const s = plane[i]
            buf[o++] = s === 0 ? 1 : s
          }
        } else {
          for (let col = 0; col < 8; col++) {
            const s = plane[base + Math.min(cx + col, cw - 1)]
            buf[o++] = s === 0 ? 1 : s
          }
        }
      }
    }
  }
}

function clamp(v: number, lo: number, hi: number): number {
  return v < lo ? lo : v > hi ? hi : v
}

export function rgbToYuv(r: number, g: number, b: number): [number, number, number] {
  const y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16
  const u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128
  const v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128
  return [clamp(y, 16, 235), clamp(u, 16, 240), clamp(v, 16, 240)]
}

// BT.601 limited range; chroma from the average colour of each 2x2 block.
export function rgbaToI420(rgba: Uint8ClampedArray, width: number, height: number): I420 {
  const [cw, ch] = chromaSize(width, height)
  const y = new Uint8Array(width * height)
  const u = new Uint8Array(cw * ch)
  const v = new Uint8Array(cw * ch)
  for (let i = 0, p = 0; i < width * height; i++, p += 4) {
    const l = ((66 * rgba[p] + 129 * rgba[p + 1] + 25 * rgba[p + 2] + 128) >> 8) + 16
    y[i] = l > 235 ? 235 : l
  }
  for (let by = 0; by < ch; by++) {
    const y0 = by * 2
    const rows = y0 + 1 < height ? 2 : 1
    for (let bx = 0; bx < cw; bx++) {
      const x0 = bx * 2
      const cols = x0 + 1 < width ? 2 : 1
      let r = 0
      let g = 0
      let b = 0
      for (let dy = 0; dy < rows; dy++) {
        let p = ((y0 + dy) * width + x0) * 4
        for (let dx = 0; dx < cols; dx++, p += 4) {
          r += rgba[p]
          g += rgba[p + 1]
          b += rgba[p + 2]
        }
      }
      const n = rows * cols
      const half = n >> 1
      r = Math.floor((r + half) / n)
      g = Math.floor((g + half) / n)
      b = Math.floor((b + half) / n)
      const cu = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128
      const cv = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128
      const i = by * cw + bx
      u[i] = clamp(cu, 16, 240)
      v[i] = clamp(cv, 16, 240)
    }
  }
  return { width, height, y, u, v }
}
