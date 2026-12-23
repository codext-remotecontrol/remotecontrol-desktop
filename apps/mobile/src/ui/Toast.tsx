import { StyleSheet, View } from 'react-native'
import Animated, { FadeInUp, FadeOutUp, ReduceMotion } from 'react-native-reanimated'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

import { useToast } from '@/state/toast'

import { Text } from './Text'

export function Toast() {
  const { text, id } = useToast()
  const insets = useSafeAreaInsets()
  return (
    <View pointerEvents="none" style={[styles.place, { top: insets.top + 8 }]}>
      {text && (
        <Animated.View
          key={id}
          entering={FadeInUp.duration(220).reduceMotion(ReduceMotion.System)}
          exiting={FadeOutUp.duration(160).reduceMotion(ReduceMotion.System)}
          style={styles.toast}
        >
          <Text kind="callout" center style={styles.text}>
            {text}
          </Text>
        </Animated.View>
      )}
    </View>
  )
}

const styles = StyleSheet.create({
  place: { position: 'absolute', left: 24, right: 24, alignItems: 'center' },
  toast: {
    backgroundColor: 'rgba(44,44,47,0.97)',
    borderRadius: 22,
    borderCurve: 'continuous',
    paddingHorizontal: 20,
    paddingVertical: 11,
    maxWidth: 420,
  },
  text: { color: '#ffffff', fontWeight: '500' },
})
