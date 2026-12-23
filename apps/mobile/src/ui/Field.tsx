import type { Ref } from 'react'
import { StyleSheet, TextInput, type TextInputInstance, type TextInputProps } from 'react-native'

import { useColors } from './theme'

type Props = TextInputProps & { ref?: Ref<TextInputInstance>; large?: boolean }

export function Field({ large, style, ...rest }: Props) {
  const colors = useColors()
  return (
    <TextInput
      placeholderTextColor={colors.faint}
      selectionColor={colors.primary}
      cursorColor={colors.primary}
      maxFontSizeMultiplier={1.5}
      {...rest}
      style={[styles.field, large && styles.large, { color: colors.text, backgroundColor: colors.fill }, style]}
    />
  )
}

const styles = StyleSheet.create({
  field: {
    minHeight: 50,
    borderRadius: 16,
    borderCurve: 'continuous',
    paddingHorizontal: 16,
    paddingVertical: 12,
    fontSize: 17,
  },
  large: {
    fontSize: 28,
    fontWeight: '600',
    textAlign: 'center',
    letterSpacing: 1,
    minHeight: 64,
    fontVariant: ['tabular-nums'],
  },
})
