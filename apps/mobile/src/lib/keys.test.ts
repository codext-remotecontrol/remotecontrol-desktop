import { describe, expect, test } from 'bun:test'

import { Mod } from '@/engine/types'

import { codeForLetter, editAction, keyBar, NO_MODIFIERS, pressModifier, usedModifiers } from './keys'

const texts = (os: 'macos' | 'windows' | 'linux') => keyBar(os, 'us').system.map((k) => k.text)
const action = (os: 'macos' | 'windows' | 'linux', id: string, layout: 'us' | 'qwertz' | 'azerty' = 'us') =>
  keyBar(os, layout).shortcuts.find((k) => k.id === id)?.action

describe('key bar', () => {
  test('modifiers follow the computer', () => {
    expect(texts('macos')).toEqual(['esc', 'tab', '⌃', '⌥', '⇧', '⌘'])
    expect(texts('windows')).toEqual(['esc', 'tab', 'Ctrl', 'Alt', 'Shift', 'Win'])
    expect(texts('linux')).toEqual(['esc', 'tab', 'Ctrl', 'Alt', 'Shift', 'Super'])
  })

  test('keys are labelled as on the keyboard of the computer', () => {
    const caps = (os: 'macos' | 'windows') =>
      keyBar(os, 'qwertz')
        .navigation.slice(1, 5)
        .map((k) => k.text)
    expect(keyBar('windows', 'qwertz').system.map((k) => k.text)).toEqual(['esc', 'tab', 'Strg', 'Alt', '⇧', 'Win'])
    expect(caps('windows')).toEqual(['Pos1', 'Ende', 'Bild↑', 'Bild↓'])
    expect(caps('macos')).toEqual(['↖', '↘', '⇞', '⇟'])
  })

  test('shortcuts use the main modifier of the computer', () => {
    expect(action('macos', 'copy')).toEqual({ type: 'tap', code: 'KeyC', modifiers: Mod.meta })
    expect(action('windows', 'copy')).toEqual({ type: 'tap', code: 'KeyC', modifiers: Mod.ctrl })
    expect(action('macos', 'search')).toEqual({ type: 'tap', code: 'Space', modifiers: Mod.meta })
    expect(action('windows', 'search')).toEqual({ type: 'tap', code: 'MetaLeft', modifiers: 0 })
    expect(action('linux', 'overview')).toBeUndefined()
  })

  test("the phone keyboard's editing buttons use the shortcuts of the computer", () => {
    expect(editAction('paste', 'linux', 'us')).toEqual({ type: 'paste' })
    expect(editAction('undo', 'macos', 'qwertz')).toEqual({ type: 'tap', code: 'KeyY', modifiers: Mod.meta })
    expect(editAction('redo', 'macos', 'us')).toEqual({ type: 'tap', code: 'KeyZ', modifiers: Mod.meta | Mod.shift })
    expect(editAction('redo', 'windows', 'qwertz')).toEqual({ type: 'tap', code: 'KeyZ', modifiers: Mod.ctrl })
    expect(editAction('nothing', null, 'us')).toBeUndefined()
  })

  test('letters are positions on the keyboard of the computer', () => {
    expect(codeForLetter('z', 'us')).toBe('KeyZ')
    expect(codeForLetter('z', 'qwertz')).toBe('KeyY')
    expect(codeForLetter('a', 'azerty')).toBe('KeyQ')
    expect(codeForLetter('c', 'azerty')).toBe('KeyC')
    expect(action('macos', 'undo', 'qwertz')).toEqual({ type: 'tap', code: 'KeyY', modifiers: Mod.meta })
  })

  test('ids are unique', () => {
    for (const os of ['macos', 'windows', 'linux'] as const) {
      const { system, arrows, shortcuts, navigation } = keyBar(os, 'us')
      const ids = [...system, ...arrows, ...shortcuts, ...navigation].map((k) => k.id)
      expect(new Set(ids).size).toBe(ids.length)
    }
  })
})

describe('sticky modifiers', () => {
  test('a tap arms, a second tap releases', () => {
    const armed = pressModifier(NO_MODIFIERS, Mod.shift, false)
    expect(armed).toEqual({ armed: Mod.shift, locked: 0 })
    expect(pressModifier(armed, Mod.shift, false)).toEqual(NO_MODIFIERS)
  })

  test('a double tap locks until the next tap', () => {
    const locked = pressModifier(pressModifier(NO_MODIFIERS, Mod.ctrl, false), Mod.ctrl, true)
    expect(locked).toEqual({ armed: 0, locked: Mod.ctrl })
    expect(usedModifiers(locked)).toEqual(locked)
    expect(pressModifier(locked, Mod.ctrl, false)).toEqual(NO_MODIFIERS)
  })

  test('a key uses up armed modifiers only', () => {
    const both = { armed: Mod.shift | Mod.alt, locked: Mod.meta }
    expect(usedModifiers(both)).toEqual({ armed: 0, locked: Mod.meta })
  })
})
