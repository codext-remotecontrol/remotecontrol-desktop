import { useReanimatedKeyboardAnimation } from 'react-native-keyboard-controller'
import Animated, { useAnimatedStyle } from 'react-native-reanimated'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

import type { AboveKeyboardProps } from './AboveKeyboard'

/**
 * A sheet on Android always ends at the bottom of the window. KeyboardAvoidingView measures it while it is still
 * sliding in and leaves a gap above the keyboard.
 */
export function AboveKeyboard({ style, children }: AboveKeyboardProps) {
  const { bottom } = useSafeAreaInsets()
  const { height } = useReanimatedKeyboardAnimation()
  const covered = Math.max(0, bottom - 12)
  const padding = useAnimatedStyle(() => ({ paddingBottom: Math.max(0, -height.value - covered) }))
  return <Animated.View style={[style, padding]}>{children}</Animated.View>
}
