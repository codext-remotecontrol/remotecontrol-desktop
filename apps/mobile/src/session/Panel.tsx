import type { ReactNode } from 'react'
import { ScrollView, StyleSheet, View } from 'react-native'
import { KeyboardAvoidingView } from 'react-native-keyboard-controller'
import Animated, { FadeIn, FadeOut } from 'react-native-reanimated'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

import { Text } from '@/ui/Text'

type Props = { title: string; body?: string; delayed?: boolean; children?: ReactNode; actions: ReactNode }

/** A message in the middle of the screen: what happened, and the one thing to do about it. */
export function Panel({ title, body, delayed, children, actions }: Props) {
  const insets = useSafeAreaInsets()
  return (
    <Animated.View
      entering={FadeIn.duration(250).delay(delayed ? 350 : 60)}
      exiting={FadeOut.duration(150)}
      style={StyleSheet.absoluteFill}
    >
      <KeyboardAvoidingView behavior="padding" style={styles.fill}>
        <ScrollView
          keyboardShouldPersistTaps="handled"
          alwaysBounceVertical={false}
          contentContainerStyle={[
            styles.page,
            {
              paddingTop: insets.top + 20,
              paddingBottom: insets.bottom + 20,
              paddingHorizontal: Math.max(insets.left, 28),
            },
          ]}
        >
          <View style={styles.column} accessibilityLiveRegion="polite">
            <Text kind="title" center accessibilityRole="header" style={styles.title}>
              {title}
            </Text>
            {body && (
              <Text kind="callout" color="muted" center>
                {body}
              </Text>
            )}
            {children}
            <View style={styles.actions}>{actions}</View>
          </View>
        </ScrollView>
      </KeyboardAvoidingView>
    </Animated.View>
  )
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  page: { flexGrow: 1, justifyContent: 'center', alignItems: 'center' },
  column: { width: '100%', maxWidth: 340, gap: 8 },
  title: { fontSize: 24, lineHeight: 30, fontWeight: '700' },
  actions: { marginTop: 20, gap: 10 },
})
