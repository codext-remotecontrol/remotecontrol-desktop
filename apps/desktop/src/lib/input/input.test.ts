import { describe, expect, it } from 'vitest'
import type { InputEvent } from '../types'
import { InputBatcher } from './batcher'
import { normalizeWheel } from './wheel'
import { computeLayout, fromRemote, toRemote } from './coords'
import { buttonsDiff, isReleaseCombo, keyAction, mouseButtonName, PressedKeys, type KeyLike } from './keys'
import { cursorCssCandidates, remoteCursorIndependent } from './cursor'

function manualBatcher() {
  const sent: InputEvent[][] = []
  const pending: (() => void)[] = []
  const b = new InputBatcher(
    (e) => sent.push(e),
    (cb) => pending.push(cb),
  )
  const tick = () => pending.splice(0).forEach((cb) => cb())
  return { b, sent, tick, pending }
}

describe('InputBatcher', () => {
  it('sends keys and buttons at once and pointer motion once per frame', () => {
    const { b, sent, tick, pending } = manualBatcher()
    b.push({ t: 'move', x: 0.1, y: 0.1 })
    expect(sent.length).toBe(0)
    expect(pending.length).toBe(1)
    b.push({ t: 'key', code: 'KeyA', down: true })
    b.push({ t: 'key', code: 'KeyA', down: false })
    expect(sent).toEqual([
      [
        { t: 'move', x: 0.1, y: 0.1 },
        { t: 'key', code: 'KeyA', down: true },
      ],
      [{ t: 'key', code: 'KeyA', down: false }],
    ])
    tick()
    expect(sent.length).toBe(2)
  })

  it('coalesces consecutive moves but keeps order around buttons', () => {
    const { b, sent, tick } = manualBatcher()
    b.push({ t: 'move', x: 0.1, y: 0.1 })
    b.push({ t: 'move', x: 0.2, y: 0.2 })
    b.push({ t: 'button', button: 'left', down: true })
    b.push({ t: 'move', x: 0.3, y: 0.3 })
    b.push({ t: 'move', x: 0.4, y: 0.4 })
    tick()
    b.push({ t: 'button', button: 'left', down: false })
    expect(sent).toEqual([
      [
        { t: 'move', x: 0.2, y: 0.2 },
        { t: 'button', button: 'left', down: true },
      ],
      [{ t: 'move', x: 0.4, y: 0.4 }],
      [{ t: 'button', button: 'left', down: false }],
    ])
  })

  it('sums consecutive wheel events and never drops keys', () => {
    const { b, sent } = manualBatcher()
    b.push({ t: 'wheel', dx: 0, dy: 10 })
    b.push({ t: 'wheel', dx: 1, dy: 5 })
    b.push({ t: 'key', code: 'ShiftLeft', down: true })
    b.push({ t: 'wheel', dx: 0, dy: 3 })
    b.push({ t: 'key', code: 'ShiftLeft', down: true })
    b.push({ t: 'key', code: 'ShiftLeft', down: false })
    expect(sent.flat()).toEqual([
      { t: 'wheel', dx: 1, dy: 15 },
      { t: 'key', code: 'ShiftLeft', down: true },
      { t: 'wheel', dx: 0, dy: 3 },
      { t: 'key', code: 'ShiftLeft', down: true },
      { t: 'key', code: 'ShiftLeft', down: false },
    ])
  })
})

describe('normalizeWheel', () => {
  it('converts lines and pages to pixels', () => {
    expect(normalizeWheel({ deltaX: 2, deltaY: -3, deltaMode: 0 }, 800)).toEqual({ dx: 2, dy: -3 })
    expect(normalizeWheel({ deltaX: 1, deltaY: 3, deltaMode: 1 }, 800)).toEqual({ dx: 16, dy: 48 })
    expect(normalizeWheel({ deltaX: 0, deltaY: 1, deltaMode: 2 }, 800)).toEqual({ dx: 0, dy: 800 })
  })
})

describe('coordinates', () => {
  it('letterboxes a wide video in a tall container', () => {
    const r = computeLayout({ width: 1000, height: 1000 }, { width: 1920, height: 1080 }, 'fit', 2)
    expect(r.width).toBeCloseTo(1000)
    expect(r.height).toBeCloseTo(562.5)
    expect(r.left).toBeCloseTo(0)
    expect(r.top).toBeCloseTo(218.75)
  })

  it('pillarboxes a tall video', () => {
    const r = computeLayout({ width: 1600, height: 800 }, { width: 1080, height: 1920 }, 'fit', 1)
    expect(r.height).toBe(800)
    expect(r.width).toBe(450)
    expect(r.left).toBe(575)
  })

  it('shows one remote pixel per device pixel in actual size', () => {
    const r = computeLayout({ width: 800, height: 600 }, { width: 2560, height: 1440 }, 'actual', 2)
    expect(r.width).toBe(1280)
    expect(r.height).toBe(720)
    expect(r.left).toBe(0)
    const small = computeLayout({ width: 800, height: 600 }, { width: 640, height: 480 }, 'actual', 1)
    expect(small).toEqual({ left: 80, top: 60, width: 640, height: 480 })
  })

  it('fills and crops', () => {
    const r = computeLayout({ width: 1000, height: 1000 }, { width: 2000, height: 1000 }, 'fill', 1)
    expect(r).toEqual({ left: -500, top: 0, width: 2000, height: 1000 })
  })

  it('maps client points to normalized remote coordinates', () => {
    const rect = { left: 0, top: 218.75, width: 1000, height: 562.5 }
    expect(toRemote(500, 500, rect)).toEqual({ x: 0.5, y: 0.5, inside: true })
    expect(toRemote(0, 218.75, rect)).toEqual({ x: 0, y: 0, inside: true })
    expect(toRemote(500, 100, rect)).toEqual({ x: 0.5, y: 0, inside: false })
    expect(toRemote(1200, 900, rect)).toEqual({ x: 1, y: 1, inside: false })
    const p = fromRemote(0.25, 0.75, rect)
    expect(toRemote(p.x, p.y, rect)).toMatchObject({ x: 0.25, y: 0.75 })
  })
})

const key = (over: Partial<KeyLike>): KeyLike => ({
  code: 'KeyA',
  key: 'a',
  ctrlKey: false,
  metaKey: false,
  shiftKey: false,
  altKey: false,
  ...over,
})

describe('keys', () => {
  it('sends shortcuts, Tab and function keys', () => {
    expect(keyAction(key({ code: 'Tab', key: 'Tab' }), true)).toBe('send')
    expect(keyAction(key({ code: 'KeyW', metaKey: true }), true)).toBe('send')
    expect(keyAction(key({ code: 'KeyR', ctrlKey: true }), false)).toBe('send')
    expect(keyAction(key({ code: 'F5', key: 'F5' }), false)).toBe('send')
    expect(keyAction(key({ code: 'Escape', key: 'Escape' }), true)).toBe('send')
  })

  it('has an escape hatch per platform', () => {
    expect(keyAction(key({ code: 'Escape', metaKey: true, shiftKey: true }), true)).toBe('release-focus')
    expect(keyAction(key({ code: 'Escape', metaKey: true, shiftKey: true }), false)).toBe('send')
    expect(keyAction(key({ code: 'Escape', ctrlKey: true, altKey: true, shiftKey: true }), false)).toBe('release-focus')
    expect(isReleaseCombo(key({ code: 'Escape', ctrlKey: true, shiftKey: true }), false)).toBe(false)
  })

  it('leaves IME composition alone', () => {
    expect(keyAction(key({ isComposing: true }), true)).toBe('compose')
    expect(keyAction(key({ keyCode: 229, key: 'Process' }), false)).toBe('compose')
    expect(keyAction(key({ code: '' }), false)).toBe('ignore')
  })

  it('derives button transitions from the buttons bitmask', () => {
    expect(buttonsDiff(0, 1)).toEqual([{ button: 'left', down: true }])
    expect(buttonsDiff(1, 3)).toEqual([{ button: 'right', down: true }])
    expect(buttonsDiff(3, 2)).toEqual([{ button: 'left', down: false }])
    expect(buttonsDiff(2, 0)).toEqual([{ button: 'right', down: false }])
    expect(buttonsDiff(0, 24)).toEqual([
      { button: 'back', down: true },
      { button: 'forward', down: true },
    ])
    expect(buttonsDiff(5, 5)).toEqual([])
  })

  it('maps mouse buttons', () => {
    expect([0, 1, 2, 3, 4, 5].map(mouseButtonName)).toEqual(['left', 'middle', 'right', 'back', 'forward', null])
  })

  it('tracks pressed keys for release-all', () => {
    const p = new PressedKeys()
    p.key('KeyA', true)
    p.button('left', true)
    expect(p.any).toBe(true)
    expect(p.key('KeyA', false)).toBe(true)
    expect(p.key('KeyB', false)).toBe(false)
    p.clear()
    expect(p.any).toBe(false)
  })
})

describe('cursor', () => {
  const shape = { id: 1, width: 64, height: 64, hotX: 10, hotY: 6, png: 'data:image/png;base64,AA' }

  it('scales the cursor with the remote picture and keeps the hotspot', () => {
    const [first] = cursorCssCandidates(shape, 0.5)
    expect(first).toBe('-webkit-image-set(url("data:image/png;base64,AA") 2.000x) 5 3, default')
    expect(cursorCssCandidates(shape, 1)[0]).toBe('url("data:image/png;base64,AA") 10 6, default')
    expect(cursorCssCandidates({ ...shape, width: 1000 }, 1)).toEqual([])
  })

  it('shows the remote cursor only when it moves on its own', () => {
    const local = { localX: 0.5, localY: 0.5, localAt: 1000, pointerInside: true }
    expect(remoteCursorIndependent({ x: 0.5, y: 0.5, visible: true }, local, 2000, 1920, 1080)).toBe(false)
    expect(remoteCursorIndependent({ x: 0.7, y: 0.5, visible: true }, local, 1100, 1920, 1080)).toBe(false)
    expect(remoteCursorIndependent({ x: 0.7, y: 0.5, visible: true }, local, 2000, 1920, 1080)).toBe(true)
    expect(remoteCursorIndependent({ x: 0.7, y: 0.5, visible: false }, local, 2000, 1920, 1080)).toBe(false)
    expect(
      remoteCursorIndependent({ x: 0.5, y: 0.5, visible: true }, { ...local, pointerInside: false }, 2000, 1, 1),
    ).toBe(true)
  })
})
