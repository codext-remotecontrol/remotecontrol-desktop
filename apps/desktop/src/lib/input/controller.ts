import type { InputEvent } from '../types'
import { InputBatcher } from './batcher'
import { toRemote, type Rect } from './coords'
import { keyAction, mouseButtonName, PressedKeys } from './keys'
import { normalizeWheel } from './wheel'

export type InputControllerOptions = {
  surface: HTMLElement
  keyboard: HTMLTextAreaElement
  getRect: () => Rect | null
  send: (events: InputEvent[]) => void
  isMac: boolean
  onReleaseFocus: () => void
  onCaptureChange: (captured: boolean) => void
  onLocalPointer: (x: number, y: number, inside: boolean) => void
}

const MODIFIERS = new Set([
  'ShiftLeft',
  'ShiftRight',
  'ControlLeft',
  'ControlRight',
  'AltLeft',
  'AltRight',
  'MetaLeft',
  'MetaRight',
  'CapsLock',
  'Fn',
])

export class InputController {
  private readonly batcher: InputBatcher
  private readonly pressed = new PressedKeys()
  private readonly pressedCodes = new Set<string>()
  private enabled = true
  private composing = false
  private readonly cleanup: (() => void)[] = []

  constructor(private readonly o: InputControllerOptions) {
    this.batcher = new InputBatcher((events) => o.send(events))
    const on = <K extends keyof HTMLElementEventMap>(
      el: HTMLElement | Window | Document,
      type: K | string,
      fn: (e: never) => void,
      opts?: AddEventListenerOptions,
    ) => {
      el.addEventListener(type, fn as EventListener, opts)
      this.cleanup.push(() => el.removeEventListener(type, fn as EventListener, opts))
    }
    const s = o.surface
    const k = o.keyboard
    on(s, 'pointermove', (e: PointerEvent) => this.onPointerMove(e))
    on(s, 'pointerdown', (e: PointerEvent) => this.onPointerDown(e))
    on(s, 'pointerup', (e: PointerEvent) => this.onPointerUp(e))
    on(s, 'pointercancel', (e: PointerEvent) => this.onPointerUp(e))
    on(s, 'pointerleave', (e: PointerEvent) => o.onLocalPointer(0, 0, e.buttons !== 0))
    on(s, 'contextmenu', (e: MouseEvent) => e.preventDefault())
    on(s, 'auxclick', (e: MouseEvent) => e.preventDefault())
    on(s, 'wheel', (e: WheelEvent) => this.onWheel(e), { passive: false })
    on(k, 'keydown', (e: KeyboardEvent) => this.onKey(e, true))
    on(k, 'keyup', (e: KeyboardEvent) => this.onKey(e, false))
    on(k, 'compositionstart', () => (this.composing = true))
    on(k, 'compositionend', (e: CompositionEvent) => {
      this.composing = false
      if (e.data && this.enabled) this.batcher.push({ t: 'text', text: e.data })
      k.value = ''
    })
    on(k, 'input', (e: InputEvent & { isComposing: boolean; data: string | null; inputType: string }) => {
      if (this.composing || e.isComposing) return
      if (e.data && e.inputType === 'insertText' && this.enabled) this.batcher.push({ t: 'text', text: e.data })
      k.value = ''
    })
    on(k, 'focus', () => o.onCaptureChange(true))
    on(k, 'blur', () => {
      this.releaseAll()
      o.onCaptureChange(false)
    })
    on(window, 'blur', () => this.releaseAll())
    on(document, 'visibilitychange', () => {
      if (document.visibilityState !== 'visible') this.releaseAll()
    })
  }

  setEnabled(enabled: boolean) {
    if (this.enabled && !enabled) this.releaseAll()
    this.enabled = enabled
  }

  capture() {
    this.o.keyboard.focus({ preventScroll: true })
  }

  private point(e: PointerEvent | WheelEvent) {
    const rect = this.o.getRect()
    if (!rect) return null
    return toRemote(e.clientX, e.clientY, rect)
  }

  private onPointerMove(e: PointerEvent) {
    const p = this.point(e)
    if (!p) return
    this.o.onLocalPointer(p.x, p.y, p.inside)
    if (!this.enabled) return
    if (!p.inside && e.buttons === 0) return
    this.batcher.push({ t: 'move', x: p.x, y: p.y })
  }

  private onPointerDown(e: PointerEvent) {
    e.preventDefault()
    this.capture()
    if (!this.enabled) return
    const p = this.point(e)
    const name = mouseButtonName(e.button)
    if (!p || !name || !p.inside) return
    this.o.surface.setPointerCapture?.(e.pointerId)
    this.batcher.push({ t: 'move', x: p.x, y: p.y })
    this.pressed.button(name, true)
    this.batcher.push({ t: 'button', button: name, down: true })
  }

  private onPointerUp(e: PointerEvent) {
    const name = mouseButtonName(e.button)
    if (this.o.surface.hasPointerCapture?.(e.pointerId)) this.o.surface.releasePointerCapture(e.pointerId)
    if (!this.enabled || !name) return
    if (!this.pressed.button(name, false)) return
    const p = this.point(e)
    if (p) this.batcher.push({ t: 'move', x: p.x, y: p.y })
    this.batcher.push({ t: 'button', button: name, down: false })
  }

  private onWheel(e: WheelEvent) {
    e.preventDefault()
    if (!this.enabled) return
    const p = this.point(e)
    if (!p?.inside) return
    const { dx, dy } = normalizeWheel(e, this.o.surface.clientHeight || window.innerHeight)
    if (dx === 0 && dy === 0) return
    this.batcher.push({ t: 'wheel', dx, dy })
  }

  private onKey(e: KeyboardEvent, down: boolean) {
    const action = keyAction(e, this.o.isMac)
    if (action === 'compose') return
    if (action === 'release-focus') {
      e.preventDefault()
      this.releaseAll()
      this.o.keyboard.blur()
      this.o.onReleaseFocus()
      return
    }
    e.preventDefault()
    e.stopPropagation()
    if (action === 'ignore' || !this.enabled) return
    if (down) {
      this.pressedCodes.add(e.code)
      this.pressed.key(e.code, true)
      this.batcher.push({ t: 'key', code: e.code, down: true })
      return
    }
    this.pressedCodes.delete(e.code)
    this.pressed.key(e.code, false)
    this.batcher.push({ t: 'key', code: e.code, down: false })
    if (this.o.isMac && (e.code === 'MetaLeft' || e.code === 'MetaRight')) {
      for (const code of [...this.pressedCodes]) {
        if (MODIFIERS.has(code)) continue
        this.pressedCodes.delete(code)
        this.pressed.key(code, false)
        this.batcher.push({ t: 'key', code, down: false })
      }
    }
  }

  sendCombo(codes: string[]) {
    if (!this.enabled) return
    for (const code of codes) this.batcher.push({ t: 'key', code, down: true })
    for (const code of [...codes].reverse()) this.batcher.push({ t: 'key', code, down: false })
  }

  sendSecureAttention() {
    if (!this.enabled) return
    this.batcher.push({ t: 'secure-attention' })
  }

  releaseAll() {
    if (!this.pressed.any && this.pressedCodes.size === 0) return
    this.pressed.clear()
    this.pressedCodes.clear()
    this.batcher.push({ t: 'release-all' })
    this.batcher.flush()
  }

  destroy() {
    this.releaseAll()
    this.cleanup.forEach((f) => f())
  }
}
