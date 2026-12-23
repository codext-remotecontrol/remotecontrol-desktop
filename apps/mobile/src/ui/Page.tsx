import type { ReactNode } from 'react'
import { StyleSheet, View } from 'react-native'
import { KeyboardAwareScrollView } from 'react-native-keyboard-controller'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

import { GUTTER } from './theme'

/** A scrolling page of groups, no wider than comfortable on a tablet. */
export function Page({ children }: { children: ReactNode }) {
  const { bottom } = useSafeAreaInsets()
  return (
    <KeyboardAwareScrollView
      contentInsetAdjustmentBehavior="automatic"
      keyboardDismissMode="interactive"
      keyboardShouldPersistTaps="handled"
      bottomOffset={24}
      contentContainerStyle={{ padding: GUTTER, paddingBottom: bottom + 32 }}
    >
      <View style={styles.groups}>{children}</View>
    </KeyboardAwareScrollView>
  )
}

const styles = StyleSheet.create({ groups: { gap: 26, width: '100%', maxWidth: 680, alignSelf: 'center' } })
