import { Pressable, StyleSheet, View } from 'react-native'
import Animated, { FadeIn, FadeOut } from 'react-native-reanimated'

import { t } from '@/i18n'
import { changeSettings, useSettings } from '@/state/settings'
import { Glass } from '@/ui/Glass'
import { Text } from '@/ui/Text'

import { gestures } from './gestures'
import { useSession } from './store'

/** The card has to fit on a small phone in landscape. */
const LARGEST = 1.3

/** The first gestures, once, in the first session. */
export function FirstGestures({ area }: { area: { top: number; bottom: number } }) {
  const seen = useSettings((s) => s.gesturesSeen)
  const mode = useSession((s) => s.pointerMode)
  if (seen) return null
  return (
    <Animated.View
      entering={FadeIn.duration(250).delay(500)}
      exiting={FadeOut.duration(150)}
      pointerEvents="box-none"
      style={[styles.place, area]}
    >
      <Pressable
        accessibilityRole="button"
        onPress={() => changeSettings({ gesturesSeen: true })}
        testID="gestures-seen"
      >
        <Glass style={styles.card}>
          {gestures[mode].slice(0, 4).map(({ does, how }) => (
            <View key={does} style={styles.row}>
              <Text kind="callout" color="muted" maxFontSizeMultiplier={LARGEST} style={styles.how}>
                {t(how)}
              </Text>
              <Text kind="callout" maxFontSizeMultiplier={LARGEST} style={styles.does}>
                {t(does)}
              </Text>
            </View>
          ))}
          <Text kind="callout" color="primary" center maxFontSizeMultiplier={LARGEST} style={styles.done}>
            {t('gestures.start')}
          </Text>
        </Glass>
      </Pressable>
    </Animated.View>
  )
}

const styles = StyleSheet.create({
  place: { position: 'absolute', left: 0, right: 0, alignItems: 'center', justifyContent: 'center' },
  card: {
    width: 330,
    maxWidth: '92%',
    borderRadius: 28,
    borderCurve: 'continuous',
    paddingHorizontal: 22,
    paddingTop: 18,
    paddingBottom: 16,
    gap: 11,
  },
  row: { flexDirection: 'row', justifyContent: 'space-between', gap: 16 },
  how: { flexShrink: 1 },
  does: { fontWeight: '600', textAlign: 'right' },
  done: { fontWeight: '600', marginTop: 6 },
})
