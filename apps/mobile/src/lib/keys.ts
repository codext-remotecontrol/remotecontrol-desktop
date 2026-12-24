import { type KeyboardLayout, Mod, type Os } from '@/engine/types'

import type { MessageKey } from '@/i18n/en'
import type { IconName } from '@/ui/icons'

export type KeyAction =
  { type: 'tap'; code: string; modifiers: number } | { type: 'modifier'; bit: number } | { type: 'paste' }

export type KeyCap = {
  id: string
  /** Printed on the key; keys without a text show their icon. */
  text?: string
  icon?: IconName
  label: MessageKey
  action: KeyAction
  repeats?: boolean
}

export type KeyBarLayout = { system: KeyCap[]; arrows: KeyCap[]; shortcuts: KeyCap[]; navigation: KeyCap[] }

const { ctrl, alt, shift, meta } = Mod

/** `KeyboardEvent.code` names positions, so a letter's code depends on the computer's keyboard layout. */
const MOVED: Record<KeyboardLayout, Record<string, string>> = {
  us: {},
  qwertz: { y: 'KeyZ', z: 'KeyY' },
  azerty: { a: 'KeyQ', q: 'KeyA', z: 'KeyW', w: 'KeyZ', m: 'Semicolon' },
}

export function codeForLetter(letter: string, layout: KeyboardLayout): string {
  return MOVED[layout][letter] ?? `Key${letter.toUpperCase()}`
}

const tap = (code: string, modifiers = 0): KeyAction => ({ type: 'tap', code, modifiers })
const modifier = (bit: number): KeyAction => ({ type: 'modifier', bit })

const MAC_MODIFIERS: KeyCap[] = [
  { id: 'ctrl', text: '⌃', label: 'key.control', action: modifier(ctrl) },
  { id: 'alt', text: '⌥', label: 'key.option', action: modifier(alt) },
  { id: 'shift', text: '⇧', label: 'key.shift', action: modifier(shift) },
  { id: 'meta', text: '⌘', label: 'key.command', action: modifier(meta) },
]

const PC_MODIFIERS = (os: Os | null, german: boolean): KeyCap[] => [
  { id: 'ctrl', text: german ? 'Strg' : 'Ctrl', label: 'key.control', action: modifier(ctrl) },
  { id: 'alt', text: 'Alt', label: 'key.alt', action: modifier(alt) },
  { id: 'shift', text: german ? '⇧' : 'Shift', label: 'key.shift', action: modifier(shift) },
  {
    id: 'meta',
    text: os === 'windows' ? 'Win' : 'Super',
    label: os === 'windows' ? 'key.windows' : 'key.super',
    action: modifier(meta),
  },
]

const ARROWS: KeyCap[] = [
  { id: 'left', icon: 'arrowLeft', label: 'key.left', action: tap('ArrowLeft'), repeats: true },
  { id: 'down', icon: 'arrowDown', label: 'key.down', action: tap('ArrowDown'), repeats: true },
  { id: 'up', icon: 'arrowUp', label: 'key.up', action: tap('ArrowUp'), repeats: true },
  { id: 'right', icon: 'arrowRight', label: 'key.right', action: tap('ArrowRight'), repeats: true },
]

const FUNCTION_KEYS = Array.from({ length: 12 }, (_, i): KeyCap => {
  const name = `F${i + 1}`
  return { id: name, text: name, label: 'key.function', action: tap(name) }
})

/** What is printed on home, end, page up and page down. */
const NAVIGATION_CAPS = {
  mac: ['↖', '↘', '⇞', '⇟'],
  pc: ['Home', 'End', 'PgUp', 'PgDn'],
  german: ['Pos1', 'Ende', 'Bild↑', 'Bild↓'],
} as const

function navigation(caps: keyof typeof NAVIGATION_CAPS): KeyCap[] {
  const [home, end, pageUp, pageDown] = NAVIGATION_CAPS[caps]
  return [
    { id: 'delete', icon: 'deleteForward', label: 'key.delete', action: tap('Delete'), repeats: true },
    { id: 'home', text: home, label: 'key.home', action: tap('Home') },
    { id: 'end', text: end, label: 'key.end', action: tap('End') },
    { id: 'pageup', text: pageUp, label: 'key.pageUp', action: tap('PageUp'), repeats: true },
    { id: 'pagedown', text: pageDown, label: 'key.pageDown', action: tap('PageDown'), repeats: true },
    ...FUNCTION_KEYS,
  ]
}

function shortcuts(os: Os | null, layout: KeyboardLayout): KeyCap[] {
  const mac = os === 'macos'
  const main = mac ? meta : ctrl
  const letter = (l: string, mods: number) => tap(codeForLetter(l, layout), mods)
  const common: KeyCap[] = [
    { id: 'paste', icon: 'paste', label: 'key.paste', action: { type: 'paste' } },
    { id: 'copy', icon: 'copy', label: 'key.copy', action: letter('c', main) },
    { id: 'cut', icon: 'cut', label: 'key.cut', action: letter('x', main) },
    { id: 'undo', icon: 'undo', label: 'key.undo', action: letter('z', main) },
    { id: 'selectAll', icon: 'selectAll', label: 'key.selectAll', action: letter('a', main) },
  ]
  const system: KeyCap[] = mac
    ? [
        { id: 'switcher', icon: 'switcher', label: 'key.switcher', action: tap('Tab', meta) },
        { id: 'search', icon: 'search', label: 'key.spotlight', action: tap('Space', meta) },
        { id: 'overview', icon: 'overview', label: 'key.missionControl', action: tap('ArrowUp', ctrl) },
        { id: 'screenshot', icon: 'screenshot', label: 'key.screenshot', action: tap('Digit5', meta | shift) },
        { id: 'closeWindow', icon: 'closeWindow', label: 'key.closeWindow', action: letter('w', meta) },
      ]
    : [
        { id: 'switcher', icon: 'switcher', label: 'key.switcher', action: tap('Tab', alt) },
        { id: 'search', icon: 'startMenu', label: 'key.start', action: tap('MetaLeft') },
        ...(os === 'windows'
          ? ([
              { id: 'overview', icon: 'overview', label: 'key.taskView', action: tap('Tab', meta) },
              { id: 'screenshot', icon: 'screenshot', label: 'key.screenshot', action: letter('s', meta | shift) },
            ] satisfies KeyCap[])
          : ([
              { id: 'screenshot', icon: 'screenshot', label: 'key.screenshot', action: tap('PrintScreen') },
            ] satisfies KeyCap[])),
        { id: 'closeWindow', icon: 'closeWindow', label: 'key.closeWindow', action: tap('F4', alt) },
      ]
  return [...common, ...system]
}

/** What an editing button of the phone's keyboard does: the key of the bar with that id, or redo. */
export function editAction(id: string, os: Os | null, layout: KeyboardLayout): KeyAction | undefined {
  if (id !== 'redo') return shortcuts(os, layout).find((k) => k.id === id)?.action
  if (os === 'windows') return tap(codeForLetter('y', layout), ctrl)
  return tap(codeForLetter('z', layout), (os === 'macos' ? meta : ctrl) | shift)
}

export function keyBar(os: Os | null, layout: KeyboardLayout): KeyBarLayout {
  const german = layout === 'qwertz'
  return {
    system: [
      { id: 'esc', text: 'esc', label: 'key.escape', action: tap('Escape') },
      { id: 'tab', text: 'tab', label: 'key.tab', action: tap('Tab'), repeats: true },
      ...(os === 'macos' ? MAC_MODIFIERS : PC_MODIFIERS(os, german)),
    ],
    arrows: ARROWS,
    shortcuts: shortcuts(os, layout),
    navigation: navigation(os === 'macos' ? 'mac' : german ? 'german' : 'pc'),
  }
}

/** Modifiers in the key bar: a tap arms one for the next key, a double tap locks it. */
export type Sticky = { armed: number; locked: number }

export const NO_MODIFIERS: Sticky = { armed: 0, locked: 0 }

export function pressModifier(state: Sticky, bit: number, doubleTap: boolean): Sticky {
  if (state.locked & bit) return { armed: state.armed & ~bit, locked: state.locked & ~bit }
  if (doubleTap) return { armed: state.armed & ~bit, locked: state.locked | bit }
  return { ...state, armed: state.armed ^ bit }
}

/** After a key was pressed only the locked modifiers stay. */
export function usedModifiers(state: Sticky): Sticky {
  return state.armed ? { armed: 0, locked: state.locked } : state
}
