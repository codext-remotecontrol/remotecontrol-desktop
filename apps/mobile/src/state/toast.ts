import { AccessibilityInfo } from 'react-native'
import { create } from 'zustand'

type State = { text: string | null; id: number }

export const useToast = create<State>(() => ({ text: null, id: 0 }))

let timer: ReturnType<typeof setTimeout> | undefined

export function toast(text: string): void {
  clearTimeout(timer)
  useToast.setState((s) => ({ text, id: s.id + 1 }))
  AccessibilityInfo.announceForAccessibility(text)
  timer = setTimeout(() => useToast.setState({ text: null }), 2400)
}
