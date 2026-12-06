import { afterEach, describe, expect, it, vi } from 'vitest'
import { VideoPipeline, type DecodeMode, type PipelineHooks } from './pipeline'

function fakeCanvas() {
  const listeners = new Map<string, EventListener>()
  return {
    listeners,
    width: 0,
    height: 0,
    getContext: () => null,
    addEventListener: (type: string, fn: EventListener) => listeners.set(type, fn),
    removeEventListener: (type: string, fn: EventListener) => {
      if (listeners.get(type) === fn) listeners.delete(type)
    },
  }
}

function hooks() {
  const modes: DecodeMode[] = []
  const h: PipelineHooks = {
    requestKeyframe: vi.fn(),
    setDecodeMode: (m) => modes.push(m),
    onModeChange: vi.fn(),
    onFirstFrame: vi.fn(),
    onFrameSize: vi.fn(),
    onAudio: vi.fn(),
    onStats: vi.fn(),
  }
  return { h, modes }
}

describe('VideoPipeline canvas', () => {
  afterEach(() => vi.unstubAllGlobals())

  it('decodes in the engine when the canvas offers neither WebGL2 nor 2D', () => {
    vi.stubGlobal('window', { location: { search: '' }, VideoDecoder: class {}, EncodedVideoChunk: class {} })
    const { h, modes } = hooks()
    const p = new VideoPipeline(h)
    p.attachCanvas(fakeCanvas() as unknown as HTMLCanvasElement)
    expect(modes).toEqual(['native'])
    expect(h.onModeChange).toHaveBeenCalledWith('native')
    p.destroy()
  })

  it('keeps the context of a lost WebGL canvas and lets go of the canvas when replaced', () => {
    const { h } = hooks()
    const p = new VideoPipeline(h)
    const first = fakeCanvas()
    p.attachCanvas(first as unknown as HTMLCanvasElement)
    const lost = first.listeners.get('webglcontextlost')
    expect(lost).toBeDefined()
    const event = { preventDefault: vi.fn() } as unknown as Event
    lost!(event)
    expect(event.preventDefault).toHaveBeenCalled()
    expect(first.listeners.has('webglcontextrestored')).toBe(true)
    p.attachCanvas(fakeCanvas() as unknown as HTMLCanvasElement)
    expect(first.listeners.size).toBe(0)
    p.destroy()
  })
})
