import type { MouseButtonName } from '../types'

export type KeyLike = {
  code: string
  key: string
  ctrlKey: boolean
  metaKey: boolean
  shiftKey: boolean
  altKey: boolean
  isComposing?: boolean
  keyCode?: number
  repeat?: boolean
}

export type KeyAction = 'send' | 'release-focus' | 'compose' | 'ignore'

export function isReleaseCombo(e: KeyLike, isMac: boolean): boolean {
  if (e.code !== 'Escape') return false
  if (isMac) return e.metaKey && e.shiftKey && !e.ctrlKey
  return e.ctrlKey && e.altKey && e.shiftKey
}

export function keyAction(e: KeyLike, isMac: boolean): KeyAction {
  if (e.isComposing || e.keyCode === 229 || e.key === 'Process') return 'compose'
  if (isReleaseCombo(e, isMac)) return 'release-focus'
  if (!e.code || e.code === 'Unidentified') return 'ignore'
  return 'send'
}

export function releaseComboLabel(isMac: boolean): string {
  return isMac ? '⇧⌘Esc' : 'Ctrl+Alt+Shift+Esc'
}

export function mouseButtonName(button: number): MouseButtonName | null {
  switch (button) {
    case 0:
      return 'left'
    case 1:
      return 'middle'
    case 2:
      return 'right'
    case 3:
      return 'back'
    case 4:
      return 'forward'
    default:
      return null
  }
}

const BUTTON_BITS: [number, MouseButtonName][] = [
  [1, 'left'],
  [2, 'right'],
  [4, 'middle'],
  [8, 'back'],
  [16, 'forward'],
]

export function buttonsDiff(prev: number, next: number): { button: MouseButtonName; down: boolean }[] {
  const out: { button: MouseButtonName; down: boolean }[] = []
  for (const [bit, name] of BUTTON_BITS) {
    const was = (prev & bit) !== 0
    const is = (next & bit) !== 0
    if (was !== is) out.push({ button: name, down: is })
  }
  return out
}

export function buttonBit(name: MouseButtonName): number {
  return BUTTON_BITS.find(([, n]) => n === name)?.[0] ?? 0
}

export class PressedKeys {
  private keys = new Set<string>()
  private buttons = new Set<MouseButtonName>()

  key(code: string, down: boolean): boolean {
    if (down) {
      this.keys.add(code)
      return true
    }
    return this.keys.delete(code)
  }

  button(name: MouseButtonName, down: boolean): boolean {
    if (down) {
      this.buttons.add(name)
      return true
    }
    return this.buttons.delete(name)
  }

  get any(): boolean {
    return this.keys.size > 0 || this.buttons.size > 0
  }

  clear() {
    this.keys.clear()
    this.buttons.clear()
  }
}
