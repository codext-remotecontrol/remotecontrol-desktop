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
    ]
    return () => subscriptions.forEach((s) => s.remove())
  }, [])
  return height
}
