import { useEffect, useState } from 'react'
import { Platform, StyleSheet, View } from 'react-native'
import Animated, { FadeInUp, FadeOutUp, ReduceMotion } from 'react-native-reanimated'
import { useSafeAreaInsets } from 'react-native-safe-area-context'
import { FullWindowOverlay } from 'react-native-screens'

import { useToast } from '@/state/toast'

import { Text } from './Text'

const LEAVE_MS = 160

export function Toast() {
  const { text, id } = useToast()
  const insets = useSafeAreaInsets()
  const [present, setPresent] = useState(false)

  useEffect(() => {
    if (text) return setPresent(true)
    const timer = setTimeout(() => setPresent(false), LEAVE_MS + 40)
    return () => clearTimeout(timer)
  }, [text])

  const content = (
    <View pointerEvents="none" style={[styles.place, { top: insets.top + 8 }]}>
      {text && (
        <Animated.View
          key={id}
          entering={FadeInUp.duration(220).reduceMotion(ReduceMotion.System)}
          exiting={FadeOutUp.duration(LEAVE_MS).reduceMotion(ReduceMotion.System)}
          style={styles.toast}
        >
          <Text kind="callout" center style={styles.text}>
            {text}
          </Text>
        </Animated.View>
      )}
    </View>
  )
  if (Platform.OS !== 'ios') return content
  // Sheets on iOS lie over everything React draws.
  return present || text ? (
    <FullWindowOverlay unstable_accessibilityContainerViewIsModal={false}>{content}</FullWindowOverlay>
  ) : null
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
