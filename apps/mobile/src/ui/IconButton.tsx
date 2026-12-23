import { Pressable, type StyleProp, StyleSheet, type ViewStyle } from 'react-native'

import { Icon } from './Icon'
import type { IconName } from './icons'
import { useColors } from './theme'

type Props = {
  icon: IconName
  label: string
  onPress: () => void
  /** `filled` sits in a round button, as in the corner of a sheet. */
  filled?: boolean
  size?: number
  color?: string
  disabled?: boolean
  style?: StyleProp<ViewStyle>
  testID?: string
}

export function IconButton({ icon, label, onPress, filled, size = 22, color, disabled, style, testID }: Props) {
  const colors = useColors()
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ disabled: !!disabled }}
      disabled={disabled}
      onPress={onPress}
      hitSlop={filled ? 6 : 0}
      testID={testID}
      style={({ pressed }) => [
        filled ? [styles.filled, { backgroundColor: colors.fill }] : styles.plain,
        { opacity: disabled ? 0.35 : pressed ? 0.5 : 1 },
        style,
      ]}
    >
      <Icon
        name={icon}
        size={filled ? 15 : size}
        weight={filled ? 'bold' : 'medium'}
        color={color ?? (filled ? colors.muted : undefined)}
      />
    </Pressable>
  )
}

const styles = StyleSheet.create({
  plain: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  filled: { width: 36, height: 36, borderRadius: 18, alignItems: 'center', justifyContent: 'center' },
})
