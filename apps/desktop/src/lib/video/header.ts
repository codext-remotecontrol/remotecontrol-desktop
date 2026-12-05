export const FLAG_KEY = 1
export const FLAG_I420 = 2
export const FLAG_OPUS = 4
export const H264_HEADER_LEN = 16
export const I420_HEADER_LEN = 24

export type H264Packet = {
  kind: 'h264'
  seq: number
  key: boolean
  tsUs: number
  data: Uint8Array
}

export type I420Packet = {
  kind: 'i420'
  seq: number
  tsUs: number
  width: number
  height: number
  y: Uint8Array
  u: Uint8Array
  v: Uint8Array
}

export type AudioPacket = {
  kind: 'opus'
  seq: number
  tsUs: number
  data: Uint8Array
}

export type VideoPacket = H264Packet | I420Packet | AudioPacket

export class PacketError extends Error {}

export function i420Sizes(width: number, height: number) {
  const cw = Math.ceil(width / 2)
  const ch = Math.ceil(height / 2)
  return { y: width * height, c: cw * ch, cw, ch }
}

function readU64(view: DataView, offset: number): number {
  const lo = view.getUint32(offset, true)
  const hi = view.getUint32(offset + 4, true)
  return hi * 0x1_0000_0000 + lo
}

export function parseVideoPacket(input: ArrayBuffer | Uint8Array): VideoPacket {
  const bytes = input instanceof Uint8Array ? input : new Uint8Array(input)
  if (bytes.byteLength < H264_HEADER_LEN) throw new PacketError('packet too short')
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const seq = view.getUint32(0, true)
  const flags = view.getUint8(4)
  const tsUs = readU64(view, 8)
  if (flags & FLAG_OPUS) {
    return { kind: 'opus', seq, tsUs, data: bytes.subarray(H264_HEADER_LEN) }
  }
  if (flags & FLAG_I420) {
    if (bytes.byteLength < I420_HEADER_LEN) throw new PacketError('i420 header too short')
    const width = view.getUint32(16, true)
    const height = view.getUint32(20, true)
    if (width === 0 || height === 0 || width > 16384 || height > 16384) {
      throw new PacketError(`bad i420 size ${width}x${height}`)
    }
    const s = i420Sizes(width, height)
    const need = I420_HEADER_LEN + s.y + 2 * s.c
    if (bytes.byteLength < need) throw new PacketError(`i420 payload ${bytes.byteLength} < ${need}`)
    const base = I420_HEADER_LEN
    return {
      kind: 'i420',
      seq,
      tsUs,
      width,
      height,
      y: bytes.subarray(base, base + s.y),
      u: bytes.subarray(base + s.y, base + s.y + s.c),
      v: bytes.subarray(base + s.y + s.c, base + s.y + 2 * s.c),
    }
  }
  return { kind: 'h264', seq, key: (flags & FLAG_KEY) !== 0, tsUs, data: bytes.subarray(H264_HEADER_LEN) }
}

export function buildH264Packet(seq: number, key: boolean, tsUs: number, data: Uint8Array): Uint8Array {
  const out = new Uint8Array(H264_HEADER_LEN + data.byteLength)
  const view = new DataView(out.buffer)
  view.setUint32(0, seq >>> 0, true)
  view.setUint8(4, key ? FLAG_KEY : 0)
  view.setUint32(8, tsUs % 0x1_0000_0000, true)
  view.setUint32(12, Math.floor(tsUs / 0x1_0000_0000), true)
  out.set(data, H264_HEADER_LEN)
  return out
}

export function buildI420Packet(
  seq: number,
  tsUs: number,
  width: number,
  height: number,
  y: Uint8Array,
  u: Uint8Array,
  v: Uint8Array,
): Uint8Array {
  const out = new Uint8Array(I420_HEADER_LEN + y.byteLength + u.byteLength + v.byteLength)
  const view = new DataView(out.buffer)
  view.setUint32(0, seq >>> 0, true)
  view.setUint8(4, FLAG_I420)
  view.setUint32(8, tsUs % 0x1_0000_0000, true)
  view.setUint32(12, Math.floor(tsUs / 0x1_0000_0000), true)
  view.setUint32(16, width, true)
  view.setUint32(20, height, true)
  out.set(y, I420_HEADER_LEN)
  out.set(u, I420_HEADER_LEN + y.byteLength)
  out.set(v, I420_HEADER_LEN + y.byteLength + u.byteLength)
  return out
}

export function buildOpusPacket(seq: number, tsUs: number, data: Uint8Array): Uint8Array {
  const out = new Uint8Array(H264_HEADER_LEN + data.byteLength)
  const view = new DataView(out.buffer)
  view.setUint32(0, seq >>> 0, true)
  view.setUint8(4, FLAG_OPUS)
  view.setUint32(8, tsUs % 0x1_0000_0000, true)
  view.setUint32(12, Math.floor(tsUs / 0x1_0000_0000), true)
  out.set(data, H264_HEADER_LEN)
  return out
}
