export type Nal = { type: number; data: Uint8Array }

export const NAL_SLICE = 1
export const NAL_IDR = 5
export const NAL_SEI = 6
export const NAL_SPS = 7
export const NAL_PPS = 8
export const NAL_AUD = 9

export function splitAnnexB(buf: Uint8Array): Nal[] {
  const starts: { at: number; len: number }[] = []
  const n = buf.length
  for (let i = 0; i + 2 < n; ) {
    if (buf[i + 2] > 1) {
      i += 3
      continue
    }
    if (buf[i] === 0 && buf[i + 1] === 0 && buf[i + 2] === 1) {
      const four = i > 0 && buf[i - 1] === 0
      starts.push({ at: four ? i - 1 : i, len: four ? 4 : 3 })
      i += 3
      continue
    }
    i++
  }
  const nals: Nal[] = []
  for (let k = 0; k < starts.length; k++) {
    const begin = starts[k].at + starts[k].len
    let end = k + 1 < starts.length ? starts[k + 1].at : n
    while (end > begin && buf[end - 1] === 0 && k + 1 < starts.length) end--
    if (end <= begin) continue
    const data = buf.subarray(begin, end)
    nals.push({ type: data[0] & 0x1f, data })
  }
  return nals
}

export function hasKeyFrame(nals: Nal[]): boolean {
  return nals.some((n) => n.type === NAL_IDR)
}
