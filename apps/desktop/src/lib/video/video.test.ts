import { describe, expect, it } from 'vitest'
import { buildH264Packet, buildI420Packet, buildOpusPacket, parseVideoPacket, PacketError } from './header'
import { hasKeyFrame, splitAnnexB } from './annexb'
import { codecString, parseSps, removeEmulationPrevention } from './sps'

const hexBytes = (h: string) => Uint8Array.from(h.match(/../g)!.map((x) => parseInt(x, 16)))

const SPS_1080_BASELINE = hexBytes('6742c028d900780227e5c044000003000400000300083c60c920')
const SPS_720_HIGH = hexBytes('6764001facd9405005bb011000000300100000030020f1831960')
const SPS_768_MAIN = hexBytes('674d4020eca02b030f3780880000030008000003001078c18cb0')
const SPS_360_HIGH444 = hexBytes('67f40016919b281405ff1380880000030008000003001078b16cb0')

describe('SPS', () => {
  it('builds the codec string from profile, constraints and level', () => {
    expect(codecString(parseSps(SPS_1080_BASELINE))).toBe('avc1.42C028')
    expect(codecString(parseSps(SPS_720_HIGH))).toBe('avc1.64001F')
    expect(codecString(parseSps(SPS_768_MAIN))).toBe('avc1.4D4020')
    expect(codecString(parseSps(SPS_360_HIGH444))).toBe('avc1.F40016')
  })

  it('reads the picture size including cropping', () => {
    expect(parseSps(SPS_1080_BASELINE)).toMatchObject({
      width: 1920,
      height: 1080,
      codedWidth: 1920,
      codedHeight: 1088,
    })
    expect(parseSps(SPS_720_HIGH)).toMatchObject({ width: 1280, height: 720 })
    expect(parseSps(SPS_768_MAIN)).toMatchObject({ width: 1366, height: 768, codedWidth: 1376 })
    expect(parseSps(SPS_360_HIGH444)).toMatchObject({ width: 640, height: 360 })
  })

  it('removes emulation prevention bytes', () => {
    expect([...removeEmulationPrevention(hexBytes('000003010000030000'))]).toEqual([0, 0, 1, 0, 0, 0, 0])
  })

  it('rejects non-SPS units', () => {
    expect(() => parseSps(hexBytes('68ce3c80'))).toThrow()
  })
})

describe('Annex B', () => {
  it('splits 3 and 4 byte start codes', () => {
    const buf = hexBytes('00000001' + '6742c028' + '000001' + '68ce3c80' + '00000001' + '6588840021')
    const nals = splitAnnexB(buf)
    expect(nals.map((n) => n.type)).toEqual([7, 8, 5])
    expect([...nals[1].data]).toEqual([0x68, 0xce, 0x3c, 0x80])
    expect(hasKeyFrame(nals)).toBe(true)
    expect(hasKeyFrame(splitAnnexB(hexBytes('0000000141e0')))).toBe(false)
  })

  it('returns nothing for garbage', () => {
    expect(splitAnnexB(hexBytes('0102030405'))).toEqual([])
  })
})

describe('video channel header', () => {
  it('parses H.264 packets', () => {
    const payload = hexBytes('000000016588')
    const pkt = buildH264Packet(42, true, 2 ** 33 + 5, payload)
    expect(pkt.byteLength).toBe(16 + 6)
    expect([...pkt.subarray(0, 8)]).toEqual([42, 0, 0, 0, 1, 0, 0, 0])
    const parsed = parseVideoPacket(pkt.buffer as ArrayBuffer)
    expect(parsed).toMatchObject({ kind: 'h264', seq: 42, key: true, tsUs: 2 ** 33 + 5 })
    if (parsed.kind !== 'h264') throw new Error('kind')
    expect([...parsed.data]).toEqual([...payload])
  })

  it('reads the key flag from bit 0 only', () => {
    const pkt = buildH264Packet(1, false, 0, new Uint8Array([0, 0, 1, 0x41]))
    expect(parseVideoPacket(pkt)).toMatchObject({ kind: 'h264', key: false })
  })

  it('parses I420 packets with odd sizes', () => {
    const w = 5
    const h = 3
    const y = new Uint8Array(w * h).fill(16)
    const u = new Uint8Array(3 * 2).fill(128)
    const v = new Uint8Array(3 * 2).fill(129)
    const pkt = buildI420Packet(7, 1000, w, h, y, u, v)
    expect([...pkt.subarray(4, 8)]).toEqual([2, 0, 0, 0])
    const parsed = parseVideoPacket(pkt)
    expect(parsed).toMatchObject({ kind: 'i420', seq: 7, tsUs: 1000, width: 5, height: 3 })
    if (parsed.kind !== 'i420') throw new Error('kind')
    expect(parsed.y.length).toBe(15)
    expect(parsed.u.length).toBe(6)
    expect(parsed.v[0]).toBe(129)
  })

  it('parses Opus audio packets', () => {
    const pkt = buildOpusPacket(9, 20_000, new Uint8Array([0xfc, 1, 2]))
    expect([...pkt.subarray(4, 8)]).toEqual([4, 0, 0, 0])
    const parsed = parseVideoPacket(pkt)
    expect(parsed).toMatchObject({ kind: 'opus', seq: 9, tsUs: 20_000 })
    if (parsed.kind !== 'opus') throw new Error('kind')
    expect([...parsed.data]).toEqual([0xfc, 1, 2])
  })

  it('rejects truncated packets', () => {
    expect(() => parseVideoPacket(new Uint8Array(10))).toThrow(PacketError)
    const pkt = buildI420Packet(1, 0, 4, 4, new Uint8Array(16), new Uint8Array(4), new Uint8Array(4))
    expect(() => parseVideoPacket(pkt.subarray(0, pkt.length - 1))).toThrow(PacketError)
  })
})

describe('BT.601 limited range conversion', () => {
  it('maps the nominal range to full RGB', async () => {
    const { yuvToRgb } = await import('./gl-renderer')
    expect(yuvToRgb(16, 128, 128)).toEqual([0, 0, 0])
    expect(yuvToRgb(235, 128, 128)).toEqual([255, 255, 255])
    const [r, g, b] = yuvToRgb(81, 90, 240)
    expect(r).toBeGreaterThan(250)
    expect(g).toBeLessThan(5)
    expect(b).toBeLessThan(5)
    const blue = yuvToRgb(41, 240, 110)
    expect(blue[2]).toBeGreaterThan(250)
    expect(blue[0]).toBeLessThan(5)
  })
})
