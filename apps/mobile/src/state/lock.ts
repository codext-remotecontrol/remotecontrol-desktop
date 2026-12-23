import { Keyboard, Platform } from 'react-native'
import { create } from 'zustand'

import { settings } from './settings'

/** Locked until the owner proves it is them; nothing may reach a computer before that. */
export const useLock = create(() => ({ locked: settings().appLock }))

// A field that keeps the focus would still take what is typed, and its keyboard would stay above the cover. On Android
// the cover is a window of its own: keys and keyboard belong to it, and the field gets both back afterwards.
useLock.subscribe(({ locked }) => {
  if (locked && Platform.OS === 'ios') Keyboard.dismiss()
})
