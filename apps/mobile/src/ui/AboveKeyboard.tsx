import type { ReactNode } from 'react'
import type { StyleProp, ViewStyle } from 'react-native'
import { KeyboardAvoidingView } from 'react-native-keyboard-controller'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

export type AboveKeyboardProps = { style?: StyleProp<ViewStyle>; children: ReactNode }

/** Keeps the bottom of a sheet above the keyboard. Its room for the home indicator shrinks to 12 points then. */
export function AboveKeyboard({ style, children }: AboveKeyboardProps) {
  const { bottom } = useSafeAreaInsets()
  return (
    <KeyboardAvoidingView
      behavior="padding"
      style={style}
      automaticOffset
      keyboardVerticalOffset={-Math.max(0, bottom - 12)}
    >
      {children}
    </KeyboardAvoidingView>
  )
}
