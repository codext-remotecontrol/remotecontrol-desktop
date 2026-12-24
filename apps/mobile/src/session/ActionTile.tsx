import { Pressable, StyleSheet, View } from 'react-native'

import { Icon } from '@/ui/Icon'
import type { IconName } from '@/ui/icons'
import { Text } from '@/ui/Text'
import { useColors } from '@/ui/theme'

type Props = {
  icon: IconName
  label: string
  badge?: string
  active?: boolean
  disabled?: boolean
  onPress: () => void
  testID?: string
}

export function ActionTile({ icon, label, badge, active, disabled, onPress, testID }: Props) {
  const colors = useColors()
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={badge ? `${label}, ${badge}` : label}
      accessibilityState={{ disabled: !!disabled, selected: !!active }}
      disabled={disabled}
      onPress={onPress}
      testID={testID}
      style={({ pressed }) => [
        styles.tile,
        { backgroundColor: pressed ? colors.press : colors.card, opacity: disabled ? 0.4 : 1 },
      ]}
    >
      <Icon name={icon} size={24} color={active ? colors.destructive : colors.text} />
      <Text kind="footnote" center numberOfLines={2} maxFontSizeMultiplier={1.25} style={styles.label}>
        {label}
      </Text>
      {badge && (
        <View style={[styles.badge, { backgroundColor: colors.destructive }]}>
          <Text kind="caption" tabular maxFontSizeMultiplier={1.2} style={styles.badgeText}>
            {badge}
          </Text>
        </View>
      )}
    </Pressable>
  )
}

const styles = StyleSheet.create({
  tile: {
    flexGrow: 1,
    flexBasis: '30%',
    minHeight: 82,
    borderRadius: 22,
    borderCurve: 'continuous',
    alignItems: 'center',
    justifyContent: 'center',
    gap: 8,
    paddingVertical: 10,
    paddingHorizontal: 4,
  },
  label: { fontWeight: '500' },
  badge: { position: 'absolute', top: 8, right: 10, borderRadius: 10, paddingHorizontal: 7, paddingVertical: 2 },
  badgeText: { color: '#ffffff', fontWeight: '600' },
})
