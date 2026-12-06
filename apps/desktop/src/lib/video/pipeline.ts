import { hasKeyFrame, NAL_SPS, splitAnnexB } from './annexb'
import { parseVideoPacket, type H264Packet, type I420Packet } from './header'
import { codecString, parseSps } from './sps'
import { FrameRenderer, I420Renderer } from './gl-renderer'

export type DecodeMode = 'webcodecs' | 'native'

export type PipelineStats = {
  mode: DecodeMode
  fps: number
  decodeMs: number
  width: number
  height: number
  codec: string | null
  hardware: boolean | null
}

export type PipelineHooks = {
  requestKeyframe: () => void
  setDecodeMode: (mode: DecodeMode) => void
  onModeChange: (mode: DecodeMode) => void
  onFirstFrame: () => void
  onFrameSize: (width: number, height: number) => void
  onAudio: (tsUs: number, data: Uint8Array) => void
  onStats: (s: PipelineStats) => void
}

type Acceleration = 'prefer-hardware' | 'no-preference' | 'prefer-software'

const KEYFRAME_THROTTLE_MS = 400
const MAX_QUEUE = 60
const MAX_DECODER_FAILURES = 3

export function webCodecsAvailable(): boolean {
  if (typeof window === 'undefined') return false
  if (new URLSearchParams(window.location.search).get('decode') === 'native') return false
  return 'VideoDecoder' in window && 'EncodedVideoChunk' in window
}

export class VideoPipeline {
  mode: DecodeMode
  private canvas: HTMLCanvasElement | null = null
  private ctx2d: CanvasRenderingContext2D | null = null
  private gl: I420Renderer | null = null
  private frameGl: FrameRenderer | null = null
  private contextLost = false
  private readonly onContextLost = (e: Event) => {
    e.preventDefault()
    this.contextLost = true
  }
  private readonly onContextRestored = () => {
    this.contextLost = false
    if (this.canvas) this.buildRenderer(this.canvas)
  }
  private decoder: VideoDecoder | null = null
  private configKey: string | null = null
  private configGen = 0
  private configuring = false
  private queue: H264Packet[] = []
  private needKey = true
  private lastKeyRequest = 0
  private pendingI420: I420Packet | null = null
  private raf = 0
  private submitted = new Map<number, number>()
  private decodeMs = 0
  private drawn = 0
  private statsTimer: ReturnType<typeof setInterval>
  private width = 0
  private height = 0
  private codec: string | null = null
  private hardware: boolean | null = null
  private failures = 0
  private avoidHardware = false
  private gotFirst = false
  private destroyed = false

  constructor(private readonly hooks: PipelineHooks) {
    this.mode = webCodecsAvailable() ? 'webcodecs' : 'native'
    this.statsTimer = setInterval(() => {
      this.hooks.onStats({
        mode: this.mode,
        fps: this.drawn,
        decodeMs: this.decodeMs,
        width: this.width,
        height: this.height,
        codec: this.codec,
        hardware: this.hardware,
      })
      this.drawn = 0
    }, 1000)
  }

  onConnected() {
    this.hooks.setDecodeMode(this.mode)
    this.needKey = true
    this.requestKeyframe(true)
  }

  onDisconnected() {
    this.gotFirst = false
    this.queue = []
    this.needKey = true
  }

  attachCanvas(canvas: HTMLCanvasElement | null) {
    if (!canvas || canvas === this.canvas) return
    this.canvas?.removeEventListener('webglcontextlost', this.onContextLost)
    this.canvas?.removeEventListener('webglcontextrestored', this.onContextRestored)
    this.canvas = canvas
    this.contextLost = false
    canvas.addEventListener('webglcontextlost', this.onContextLost)
    canvas.addEventListener('webglcontextrestored', this.onContextRestored)
    this.buildRenderer(canvas)
  }

  private buildRenderer(canvas: HTMLCanvasElement) {
    this.gl?.destroy()
    this.gl = null
    this.frameGl?.destroy()
    this.frameGl = null
    this.ctx2d = null
    if (this.mode === 'native') {
      try {
        this.gl = new I420Renderer(canvas)
      } catch {
        this.gl = null
      }
    } else {
      try {
        this.frameGl = new FrameRenderer(canvas)
      } catch {
        this.ctx2d = canvas.getContext('2d', { alpha: false, desynchronized: true })
        if (!this.ctx2d) {
          this.switchToNative()
          return
        }
      }
    }
    this.needKey = true
    this.requestKeyframe(true)
  }

  push(buffer: ArrayBuffer) {
    if (this.destroyed) return
    let pkt
    try {
      pkt = parseVideoPacket(buffer)
    } catch {
      this.requestKeyframe()
      return
    }
    if (pkt.kind === 'opus') {
      this.hooks.onAudio(pkt.tsUs, pkt.data)
      return
    }
    if (pkt.kind === 'i420') {
      if (this.mode !== 'native') return
      this.pendingI420 = pkt
      this.schedule()
      return
    }
    if (this.mode !== 'webcodecs') return
    this.handleH264(pkt)
  }

  resetForNewStream() {
    this.needKey = true
    this.queue = []
    this.requestKeyframe(true)
  }

  private requestKeyframe(force = false) {
    const now = performance.now()
    if (!force && now - this.lastKeyRequest < KEYFRAME_THROTTLE_MS) return
    this.lastKeyRequest = now
    this.hooks.requestKeyframe()
  }

  private handleH264(pkt: H264Packet) {
    const nals = splitAnnexB(pkt.data)
    const key = pkt.key || hasKeyFrame(nals)
    pkt.key = key
    const sps = nals.find((n) => n.type === NAL_SPS)
    if (sps) {
      const k = Array.from(sps.data, (b) => b.toString(16).padStart(2, '0')).join('')
      if (k !== this.configKey) {
        this.queue = []
        void this.configure(sps.data, k)
      }
    }
    if (this.configuring || !this.decoder || this.decoder.state !== 'configured') {
      if (key) this.queue = [pkt]
      else if (this.queue.length > 0 && this.queue.length < MAX_QUEUE) this.queue.push(pkt)
      else if (!this.configuring) this.requestKeyframe()
      return
    }
    this.decode(pkt)
  }

  private decode(pkt: H264Packet) {
    const dec = this.decoder
    if (!dec || dec.state !== 'configured') return
    if (this.needKey && !pkt.key) {
      this.requestKeyframe()
      return
    }
    if (dec.decodeQueueSize > 8 && !pkt.key) {
      this.needKey = true
      this.requestKeyframe()
      return
    }
    this.needKey = false
    this.submitted.set(pkt.tsUs, performance.now())
    if (this.submitted.size > 120) this.submitted.clear()
    try {
      dec.decode(new EncodedVideoChunk({ type: pkt.key ? 'key' : 'delta', timestamp: pkt.tsUs, data: pkt.data }))
    } catch {
      this.fail()
    }
  }

  private async configure(spsNal: Uint8Array, key: string) {
    let sps
    try {
      sps = parseSps(spsNal)
    } catch {
      this.requestKeyframe()
      return
    }
    this.configKey = key
    const gen = ++this.configGen
    const codec = codecString(sps)
    this.configuring = true
    const base: VideoDecoderConfig = {
      codec,
      codedWidth: sps.codedWidth,
      codedHeight: sps.codedHeight,
      optimizeForLatency: true,
    }
    const order: Acceleration[] = this.avoidHardware
      ? ['prefer-software', 'no-preference']
      : ['prefer-hardware', 'no-preference', 'prefer-software']
    let chosen: VideoDecoderConfig | null = null
    for (const hw of order) {
      try {
        const res = await VideoDecoder.isConfigSupported({ ...base, hardwareAcceleration: hw })
        if (res.supported) {
          chosen = { ...base, hardwareAcceleration: hw }
          this.hardware = hw === 'prefer-hardware' ? true : hw === 'prefer-software' ? false : null
          break
        }
      } catch {
        /* try the next option */
      }
    }
    if (this.destroyed || gen !== this.configGen) return
    this.configuring = false
    if (!chosen) {
      this.switchToNative()
      return
    }
    this.codec = codec
    try {
      if (!this.decoder || this.decoder.state === 'closed') this.decoder = this.createDecoder()
      this.decoder.configure(chosen)
    } catch {
      this.fail()
      return
    }
    this.needKey = true
    const queued = this.queue
    this.queue = []
    for (const p of queued) this.decode(p)
    if (queued.length === 0) this.requestKeyframe(true)
  }

  private createDecoder() {
    return new VideoDecoder({
      output: (frame) => {
        this.failures = 0
        const t0 = this.submitted.get(frame.timestamp)
        if (t0 != null) {
          this.submitted.delete(frame.timestamp)
          const d = performance.now() - t0
          this.decodeMs = this.decodeMs === 0 ? d : this.decodeMs * 0.9 + d * 0.1
        }
        if (this.destroyed || this.mode !== 'webcodecs') {
          frame.close()
          return
        }
        // Drawn right away: the page's next rendering update shows it, so waiting for an animation frame only
        // delays the frame without making it reach the screen sooner.
        this.drawFrame(frame)
      },
      error: () => this.fail(),
    })
  }

  private fail() {
    if (this.destroyed || this.mode !== 'webcodecs') return
    this.failures++
    if (this.failures >= MAX_DECODER_FAILURES) {
      this.switchToNative()
      return
    }
    if (this.hardware !== false) this.avoidHardware = true
    try {
      if (this.decoder && this.decoder.state !== 'closed') this.decoder.close()
    } catch {
      /* already closed */
    }
    this.decoder = null
    this.configKey = null
    this.configGen++
    this.configuring = false
    this.needKey = true
    this.queue = []
    this.requestKeyframe()
  }

  private switchToNative() {
    if (this.mode === 'native') return
    try {
      if (this.decoder && this.decoder.state !== 'closed') this.decoder.close()
    } catch {
      /* ignore */
    }
    this.decoder = null
    this.queue = []
    this.mode = 'native'
    this.codec = null
    this.hardware = null
    this.hooks.setDecodeMode('native')
    this.hooks.onModeChange('native')
  }

  private schedule() {
    if (this.raf) return
    this.raf = requestAnimationFrame(() => {
      this.raf = 0
      this.draw()
    })
  }

  private setSize(w: number, h: number) {
    if (w === this.width && h === this.height) return
    this.width = w
    this.height = h
    this.hooks.onFrameSize(w, h)
  }

  private drawFrame(frame: VideoFrame) {
    const w = frame.displayWidth
    const h = frame.displayHeight
    try {
      if (this.contextLost) {
        return
      } else if (this.frameGl) {
        this.frameGl.draw(frame)
      } else if (this.canvas && this.ctx2d) {
        if (this.canvas.width !== w || this.canvas.height !== h) {
          this.canvas.width = w
          this.canvas.height = h
        }
        this.ctx2d.drawImage(frame, 0, 0, w, h)
      } else {
        return
      }
      this.setSize(w, h)
      this.markDrawn()
    } catch {
      // WebGL that can't take a VideoFrame: decode in the engine instead.
      this.switchToNative()
    } finally {
      frame.close()
    }
  }

  private draw() {
    const p = this.pendingI420
    if (!p) return
    this.pendingI420 = null
    if (this.gl && !this.contextLost) {
      this.gl.draw(p)
      this.setSize(p.width, p.height)
      this.markDrawn()
    }
  }

  /** The picture shown right now as PNG, in the remote screen's resolution; null before the first frame. */
  snapshot(): Promise<Blob | null> {
    const canvas = this.canvas
    if (!canvas || !this.gotFirst || !canvas.width) return Promise.resolve(null)
    this.gl?.redraw()
    this.frameGl?.redraw()
    return new Promise((resolve) => canvas.toBlob(resolve, 'image/png'))
  }

  private markDrawn() {
    this.drawn++
    if (!this.gotFirst) {
      this.gotFirst = true
      this.hooks.onFirstFrame()
    }
  }

  destroy() {
    this.destroyed = true
    this.canvas?.removeEventListener('webglcontextlost', this.onContextLost)
    this.canvas?.removeEventListener('webglcontextrestored', this.onContextRestored)
    clearInterval(this.statsTimer)
    if (this.raf) cancelAnimationFrame(this.raf)
    try {
      if (this.decoder && this.decoder.state !== 'closed') this.decoder.close()
    } catch {
      /* ignore */
    }
    this.gl?.destroy()
    this.frameGl?.destroy()
  }
}
