import { useEffect, useState } from 'react'
import { KeyboardEvents } from 'react-native-keyboard-controller'

/** Height of the keyboard as soon as it starts to move. The key bar itself follows it on the UI thread. */
export function useKeyboardHeight(): number {
  const [height, setHeight] = useState(0)
  useEffect(() => {
    const subscriptions = [
      KeyboardEvents.addListener('keyboardWillShow', (e) => setHeight(e.height)),
      KeyboardEvents.addListener('keyboardDidShow', (e) => setHeight(e.height)),
      KeyboardEvents.addListener('keyboardWillHide', () => setHeight(0)),
      // The only one Android sends when the screen turns.
      KeyboardEvents.addListener('keyboardDidHide', () => setHeight(0)),
    ]
    return () => subscriptions.forEach((s) => s.remove())
  }, [])
  return height
}

const SETTLES_MS = 700

/** The keyboard is open but floats or is a real one: nothing at the bottom moves, so the key bar comes on its own. */
export function useDetachedKeyboard(open: boolean, height: number): boolean {
  const [detached, setDetached] = useState(false)
  const waiting = open && height === 0
  useEffect(() => {
    if (!waiting) return setDetached(false)
    const timer = setTimeout(() => setDetached(true), SETTLES_MS)
    return () => clearTimeout(timer)
  }, [waiting])
  return detached
}
