import { scheduleNext, type Schedule } from './schedule'

export type AudioPlayerState = 'off' | 'starting' | 'playing' | 'unavailable' | 'error'

export function audioPlaybackAvailable(): boolean {
  return typeof window !== 'undefined' && 'AudioDecoder' in window && 'AudioContext' in window
}

/** Decodes Opus packets with WebCodecs and plays them with a small jitter buffer. */
export class AudioPlayer {
  private ctx: AudioContext | null = null
  private decoder: AudioDecoder | null = null
  private sampleRate = 48_000
  private channels = 2
  private schedule: Schedule = { next: 0, started: false }
  private gain: GainNode | null = null
  private enabled = false
  private sources = new Set<AudioBufferSourceNode>()
  private enabledAt = 0
  private heard = false

  constructor(
    private readonly onState: (s: AudioPlayerState) => void,
    /** Once per enable: milliseconds from switching sound on to the first decoded sound. */
    private readonly onFirstSound?: (ms: number) => void,
  ) {}

  configure(sampleRate: number, channels: number) {
    if (sampleRate === this.sampleRate && channels === this.channels && this.decoder) return
    this.sampleRate = sampleRate
    this.channels = channels
    if (this.enabled) void this.restart()
  }

  /** Must be called from a user gesture the first time (autoplay rules). */
  async setEnabled(on: boolean) {
    this.enabled = on
    if (!on) {
      this.stop()
      this.onState('off')
      return
    }
    if (!audioPlaybackAvailable()) {
      this.onState('unavailable')
      return
    }
    this.enabledAt = performance.now()
    this.heard = false
    await this.restart()
  }

  private async restart() {
    this.stop()
    this.onState('starting')
    try {
      const support = await AudioDecoder.isConfigSupported({
        codec: 'opus',
        sampleRate: this.sampleRate,
        numberOfChannels: this.channels,
      })
      if (!support.supported) {
        this.onState('unavailable')
        return
      }
      this.ctx = new AudioContext({ sampleRate: this.sampleRate, latencyHint: 'interactive' })
      await this.ctx.resume()
      this.gain = this.ctx.createGain()
      this.gain.connect(this.ctx.destination)
      this.decoder = new AudioDecoder({
        output: (data) => this.play(data),
        error: () => this.onState('error'),
      })
      this.decoder.configure({ codec: 'opus', sampleRate: this.sampleRate, numberOfChannels: this.channels })
      this.schedule = { next: 0, started: false }
      this.onState('playing')
    } catch {
      this.stop()
      this.onState('error')
    }
  }

  push(tsUs: number, data: Uint8Array) {
    const dec = this.decoder
    if (!this.enabled || !dec || dec.state !== 'configured') return
    if (dec.decodeQueueSize > 25) return
    try {
      dec.decode(new EncodedAudioChunk({ type: 'key', timestamp: tsUs, data }))
    } catch {
      this.onState('error')
    }
  }

  private play(data: AudioData) {
    const ctx = this.ctx
    if (!ctx || !this.gain) {
      data.close()
      return
    }
    if (!this.heard) {
      this.heard = true
      this.onFirstSound?.(performance.now() - this.enabledAt)
    }
    const frames = data.numberOfFrames
    const channels = Math.min(data.numberOfChannels, 2)
    const buffer = ctx.createBuffer(channels, frames, data.sampleRate)
    for (let c = 0; c < channels; c++) {
      const plane = new Float32Array(frames)
      data.copyTo(plane, { planeIndex: c, format: 'f32-planar' })
      buffer.copyToChannel(plane, c)
    }
    data.close()
    const at = scheduleNext(this.schedule, ctx.currentTime, buffer.duration)
    const src = ctx.createBufferSource()
    src.buffer = buffer
    src.connect(this.gain)
    src.onended = () => this.sources.delete(src)
    this.sources.add(src)
    src.start(at)
  }

  private stop() {
    for (const s of this.sources) {
      try {
        s.stop()
      } catch {
        /* already stopped */
      }
    }
    this.sources.clear()
    try {
      if (this.decoder && this.decoder.state !== 'closed') this.decoder.close()
    } catch {
      /* ignore */
    }
    this.decoder = null
    void this.ctx?.close().catch(() => {})
    this.ctx = null
    this.gain = null
  }

  destroy() {
    this.enabled = false
    this.stop()
  }
}
