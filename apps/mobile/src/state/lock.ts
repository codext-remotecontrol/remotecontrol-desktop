import { Keyboard } from 'react-native'
import { create } from 'zustand'

import { settings } from './settings'

/** Locked until the owner proves it is them; nothing may reach a computer before that. */
export const useLock = create(() => ({ locked: settings().appLock }))

// A field that keeps the focus would still take what is typed, and its keyboard would stay above the cover.
useLock.subscribe(({ locked }) => {
  if (locked) Keyboard.dismiss()
})
