import { requireNativeView } from 'expo'
import type { Ref } from 'react'
import type { ViewProps } from 'react-native'

import type { PointerMode } from '../types'

export type RemoteScreenRef = {
  /** Back to the whole screen, animated. */
  resetZoom(): Promise<void>
}

export type RemoteScreenProps = ViewProps & {
  ref?: Ref<RemoteScreenRef>
  session: string
  pointerMode: PointerMode
  /** Shows the on-screen keyboard. Typed text goes straight to the computer. */
  keyboard: boolean
  /** False while the app is locked: no focus, keyboard, touch, key or mouse reaches the computer. Default true. */
  inputEnabled?: boolean
  /** Modifiers held in the key bar (`Mod` bits). They apply to the next typed character or click. */
  modifiers: number
  /** Swipe up scrolls down, as on a phone. */
  naturalScrolling: boolean
  /** 0.5 to 3; how far the pointer travels in trackpad mode. */
  pointerSpeed: number
  /** 0.5 to 3. */
  scrollSpeed: number
  haptics: boolean
  /** Parts of the view that other UI covers, in points: the picture stays clear of them. */
  obscured: { top: number; right: number; bottom: number; left: number }

  /** The first picture of the session is on screen. */
  onFirstFrame?: () => void
  /** Sticky modifiers were used up by a key or click. */
  onModifiersUsed?: () => void
  /** The keyboard was closed by the system or a hardware keyboard took over. */
  onKeyboardClosed?: () => void
  /** Android: the on-screen keyboard asks for a key of the key bar by its id, such as `paste`. */
  onEditAction?: (e: { nativeEvent: { action: string } }) => void
  /** iPad, in a window smaller than the screen: this much of the keyboard's height is not over the window. */
  onKeyboardOutside?: (e: { nativeEvent: { height: number } }) => void
  onZoomChange?: (e: { nativeEvent: { scale: number } }) => void
  /** Three-finger tap: show or hide the controls. */
  onToggleControls?: () => void
  /** The person started (true) or stopped (false) using the screen, to fade controls. */
  onInteraction?: (e: { nativeEvent: { active: boolean } }) => void
}

export const RemoteScreen = requireNativeView<RemoteScreenProps>('RemoteEngine')
