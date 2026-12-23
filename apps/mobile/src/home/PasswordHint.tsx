import { StyleSheet, View } from 'react-native'

import { t } from '@/i18n'
import { useComputers } from '@/state/computers'
import { changeSettings, useSettings } from '@/state/settings'
import { IconButton } from '@/ui/IconButton'
import { Text } from '@/ui/Text'
import { useColors } from '@/ui/theme'

/** Shown once, after the first session with a one-time password. */
export function PasswordHint() {
  const colors = useColors()
  const id = useSettings((s) => s.passwordHint)
  const name = useComputers((s) => s.computers.find((c) => c.id === id)?.name)
  if (!name) return null
  return (
    <View style={[styles.hint, { backgroundColor: colors.card }]}>
      <Text kind="footnote" color="muted" style={styles.text}>
        {t('home.passwordHint', { name })}
      </Text>
      <IconButton
        icon="close"
        size={14}
        color={colors.faint}
        label={t('common.close')}
        onPress={() => changeSettings({ passwordHint: 'done' })}
      />
    </View>
  )
}

const styles = StyleSheet.create({
  hint: {
    flexDirection: 'row',
    alignItems: 'center',
    borderRadius: 20,
    borderCurve: 'continuous',
    paddingLeft: 18,
    paddingRight: 4,
    paddingVertical: 10,
  },
  text: { flex: 1 },
})
