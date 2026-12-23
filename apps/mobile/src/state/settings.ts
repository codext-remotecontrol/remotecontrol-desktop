import * as Device from 'expo-device'
import { getLocales } from 'expo-localization'
import { create } from 'zustand'
import { persist } from 'zustand/middleware'

import type { KeyboardLayout, PointerMode, Quality } from '@/engine'
import type { Dock } from '@/session/layout'

import { syncStorage } from './storage'

export type Appearance = 'system' | 'light' | 'dark'

export type Settings = {
  deviceName: string
  pointerMode: PointerMode
  pointerSpeed: number
  scrollSpeed: number
  naturalScrolling: boolean
  haptics: boolean
  quality: Quality
  sound: boolean
  clipboardSync: boolean
  keyboardLayout: KeyboardLayout
  appearance: Appearance
  appLock: boolean
  relayUrl: string | null
  gesturesSeen: boolean
  /** Where the person dragged the controls. */
  docks: { portrait?: Dock; landscape?: Dock }
  /** The computer to mention in the one hint about permanent passwords; null before, 'done' after it was shown. */
  passwordHint: string | null
}

export const isTablet = Device.deviceType === Device.DeviceType.TABLET

const LAYOUTS: Record<string, KeyboardLayout> = { de: 'qwertz', fr: 'azerty' }

const defaults: Settings = {
  deviceName: Device.deviceName ?? Device.modelName ?? 'Phone',
  pointerMode: isTablet ? 'touch' : 'trackpad',
  pointerSpeed: 1,
  scrollSpeed: 1,
  naturalScrolling: true,
  haptics: true,
  quality: 'balanced',
  sound: false,
  clipboardSync: true,
  keyboardLayout: LAYOUTS[getLocales()[0]?.languageCode ?? ''] ?? 'us',
  appearance: 'system',
  appLock: false,
  relayUrl: null,
  gesturesSeen: false,
  docks: {},
  passwordHint: null,
}

export const useSettings = create<Settings>()(
  persist(() => defaults, { name: 'settings', storage: syncStorage<Settings>(), version: 1 }),
)

export const settings = () => useSettings.getState()
export const changeSettings = (patch: Partial<Settings>) => useSettings.setState(patch)
