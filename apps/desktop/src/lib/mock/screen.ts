import { DesktopScene, type DirtyRect } from './scene'
import { H264TestEncoder, rgbaToI420, type I420 } from './h264'
import type { Os } from '../types'

export class MockScreen {
  readonly scene: DesktopScene
  private readonly frame: I420
  private readonly encoder: H264TestEncoder
  private changed = true

  constructor(
    readonly width: number,
    readonly height: number,
    os: Os,
    hostName: string,
    login = false,
  ) {
    this.scene = new DesktopScene(width, height, os, hostName, login)
    const cw = Math.ceil(width / 2)
    const ch = Math.ceil(height / 2)
    this.frame = {
      width,
      height,
      y: new Uint8Array(width * height),
      u: new Uint8Array(cw * ch),
      v: new Uint8Array(cw * ch),
    }
    this.encoder = new H264TestEncoder(width, height)
    this.sync()
  }

  private sync() {
    for (const r of this.scene.takeDirty()) this.convert(r)
  }

  private convert(r: DirtyRect) {
    const x0 = r.x & ~1
    const y0 = r.y & ~1
    const x1 = Math.min(this.width, (r.x + r.w + 1) & ~1 || this.width)
    const y1 = Math.min(this.height, (r.y + r.h + 1) & ~1 || this.height)
    const w = x1 - x0
    const h = y1 - y0
    if (w <= 0 || h <= 0) return
    const img = this.scene.ctx.getImageData(x0, y0, w, h)
    const part = rgbaToI420(img.data, w, h)
    const W = this.width
    for (let row = 0; row < h; row++) {
      this.frame.y.set(part.y.subarray(row * w, row * w + w), (y0 + row) * W + x0)
    }
    const cw = Math.ceil(w / 2)
    const CW = Math.ceil(W / 2)
    const ch = Math.ceil(h / 2)
    for (let row = 0; row < ch; row++) {
      const dst = (y0 / 2 + row) * CW + x0 / 2
      this.frame.u.set(part.u.subarray(row * cw, row * cw + cw), dst)
      this.frame.v.set(part.v.subarray(row * cw, row * cw + cw), dst)
    }
    this.changed = true
  }

  tick(nowMs: number) {
    this.scene.tick(nowMs)
    this.sync()
  }

  key(code: string, shift: boolean) {
    this.scene.key(code, shift)
    this.sync()
  }

  text(t: string) {
    this.scene.text(t)
    this.sync()
  }

  encode(forceKey: boolean): { data: Uint8Array; key: boolean } | null {
    const out = this.encoder.encode(this.frame, forceKey)
    this.changed = false
    return out
  }

  takeI420(force: boolean): I420 | null {
    if (!this.changed && !force) return null
    this.changed = false
    return this.frame
  }
}
