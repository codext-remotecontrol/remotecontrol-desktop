import { ActivityIndicator, Pressable, type StyleProp, StyleSheet, View, type ViewStyle } from 'react-native'

import { Icon } from './Icon'
import type { IconName } from './icons'
import { Text } from './Text'
import { useColors } from './theme'

type Variant = 'primary' | 'secondary' | 'plain' | 'destructive'

type Props = {
  title: string
  onPress: () => void
  variant?: Variant
  icon?: IconName
  disabled?: boolean
  busy?: boolean
  style?: StyleProp<ViewStyle>
  testID?: string
}

export function Button({ title, onPress, variant = 'primary', icon, disabled, busy, style, testID }: Props) {
  const colors = useColors()
  const color =
    variant === 'primary'
      ? '#ffffff'
      : { secondary: colors.text, plain: colors.primary, destructive: colors.destructive }[variant]
  const background = { primary: colors.primary, secondary: colors.fill, destructive: colors.fill, plain: undefined }[
    variant
  ]
  const off = disabled || busy
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={title}
      accessibilityState={{ disabled: !!off, busy: !!busy }}
      disabled={off}
      onPress={onPress}
      testID={testID}
      style={({ pressed }) => [
        styles.button,
        { backgroundColor: background, opacity: disabled ? 0.4 : pressed ? 0.7 : 1 },
        style,
      ]}
    >
      <View style={[styles.content, busy && styles.hidden]}>
        {icon && <Icon name={icon} size={20} color={color} />}
        <Text kind="headline" style={{ color }} maxFontSizeMultiplier={1.4} numberOfLines={1} adjustsFontSizeToFit>
          {title}
        </Text>
      </View>
      {busy && <ActivityIndicator color={color} style={StyleSheet.absoluteFill} />}
    </Pressable>
  )
}

const styles = StyleSheet.create({
  button: {
    minHeight: 50,
    paddingHorizontal: 22,
    paddingVertical: 12,
    borderRadius: 25,
    borderCurve: 'continuous',
    justifyContent: 'center',
  },
  content: { flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: 8 },
  hidden: { opacity: 0 },
})
