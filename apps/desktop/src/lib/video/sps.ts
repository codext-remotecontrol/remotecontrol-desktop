export type Sps = {
  profileIdc: number
  constraintFlags: number
  levelIdc: number
  width: number
  height: number
  codedWidth: number
  codedHeight: number
}

export function removeEmulationPrevention(nal: Uint8Array): Uint8Array {
  const out = new Uint8Array(nal.length)
  let o = 0
  let zeros = 0
  for (let i = 0; i < nal.length; i++) {
    const b = nal[i]
    if (zeros >= 2 && b === 3) {
      zeros = 0
      continue
    }
    out[o++] = b
    zeros = b === 0 ? zeros + 1 : 0
  }
  return out.subarray(0, o)
}

export class BitReader {
  private pos = 0
  constructor(private readonly buf: Uint8Array) {}

  bit(): number {
    const byte = this.pos >> 3
    if (byte >= this.buf.length) throw new RangeError('read past end of SPS')
    const v = (this.buf[byte] >> (7 - (this.pos & 7))) & 1
    this.pos++
    return v
  }

  bits(n: number): number {
    let v = 0
    for (let i = 0; i < n; i++) v = v * 2 + this.bit()
    return v
  }

  ue(): number {
    let zeros = 0
    while (this.bit() === 0) {
      zeros++
      if (zeros > 31) throw new RangeError('bad exp-golomb code')
    }
    return 2 ** zeros - 1 + this.bits(zeros)
  }

  se(): number {
    const k = this.ue()
    return k % 2 === 1 ? (k + 1) / 2 : -(k / 2)
  }
}

const HIGH_PROFILES = new Set([100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135])

function skipScalingList(r: BitReader, size: number) {
  let last = 8
  let next = 8
  for (let j = 0; j < size; j++) {
    if (next !== 0) {
      const delta = r.se()
      next = (last + delta + 256) % 256
    }
    last = next === 0 ? last : next
  }
}

export function parseSps(nal: Uint8Array): Sps {
  const rbsp = removeEmulationPrevention(nal)
  if (rbsp.length < 4 || (rbsp[0] & 0x1f) !== 7) throw new Error('not an SPS NAL unit')
  const profileIdc = rbsp[1]
  const constraintFlags = rbsp[2]
  const levelIdc = rbsp[3]
  const r = new BitReader(rbsp.subarray(4))
  r.ue()
  let chromaFormatIdc = 1
  let separateColourPlane = 0
  if (HIGH_PROFILES.has(profileIdc)) {
    chromaFormatIdc = r.ue()
    if (chromaFormatIdc === 3) separateColourPlane = r.bit()
    r.ue()
    r.ue()
    r.bit()
    if (r.bit()) {
      const lists = chromaFormatIdc !== 3 ? 8 : 12
      for (let i = 0; i < lists; i++) {
        if (r.bit()) skipScalingList(r, i < 6 ? 16 : 64)
      }
    }
  }
  r.ue()
  const pocType = r.ue()
  if (pocType === 0) {
    r.ue()
  } else if (pocType === 1) {
    r.bit()
    r.se()
    r.se()
    const n = r.ue()
    for (let i = 0; i < n; i++) r.se()
  }
  r.ue()
  r.bit()
  const widthMbs = r.ue() + 1
  const heightMapUnits = r.ue() + 1
  const frameMbsOnly = r.bit()
  if (!frameMbsOnly) r.bit()
  r.bit()
  const codedWidth = widthMbs * 16
  const codedHeight = heightMapUnits * 16 * (2 - frameMbsOnly)
  let width = codedWidth
  let height = codedHeight
  if (r.bit()) {
    const left = r.ue()
    const right = r.ue()
    const top = r.ue()
    const bottom = r.ue()
    const arrayType = separateColourPlane ? 0 : chromaFormatIdc
    const cropX = arrayType === 0 ? 1 : arrayType === 3 ? 1 : 2
    const cropY = (arrayType === 1 ? 2 : 1) * (2 - frameMbsOnly)
    width = codedWidth - cropX * (left + right)
    height = codedHeight - cropY * (top + bottom)
  }
  return { profileIdc, constraintFlags, levelIdc, width, height, codedWidth, codedHeight }
}

const hex = (n: number) => n.toString(16).toUpperCase().padStart(2, '0')

export function codecString(sps: Pick<Sps, 'profileIdc' | 'constraintFlags' | 'levelIdc'>): string {
  return `avc1.${hex(sps.profileIdc)}${hex(sps.constraintFlags)}${hex(sps.levelIdc)}`
}
