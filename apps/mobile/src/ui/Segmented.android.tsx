import { Pressable, StyleSheet, View } from 'react-native'

import type { SegmentedProps } from './Segmented'
import { Text } from './Text'
import { useColors } from './theme'

/** The one from Material grows with the system's text size until words leave their segment. */
export function Segmented<T extends string>({ label, value, options, onChange }: SegmentedProps<T>) {
  const colors = useColors()
  return (
    <View
      accessibilityRole="radiogroup"
      accessibilityLabel={label}
      style={[styles.track, { backgroundColor: colors.card }]}
    >
      {options.map((option) => {
        const selected = option.value === value
        return (
          <Pressable
            key={option.value}
            accessibilityRole="radio"
            accessibilityState={{ checked: selected }}
            onPress={() => !selected && onChange(option.value)}
            style={({ pressed }) => [
              styles.segment,
              (selected || pressed) && { backgroundColor: selected ? colors.selected : colors.press },
            ]}
          >
            <Text
              kind="callout"
              center
              numberOfLines={1}
              adjustsFontSizeToFit
              minimumFontScale={0.7}
              maxFontSizeMultiplier={1.5}
              style={selected && styles.selected}
            >
              {option.label}
            </Text>
          </Pressable>
        )
      })}
    </View>
  )
}

const styles = StyleSheet.create({
  track: { flexDirection: 'row', borderRadius: 24, padding: 4, gap: 4 },
  segment: { flex: 1, minHeight: 40, borderRadius: 20, justifyContent: 'center', paddingHorizontal: 8 },
  selected: { fontWeight: '600' },
})
