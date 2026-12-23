import { MenuView } from '@expo/ui/community/menu'
import { StyleSheet, View } from 'react-native'

import { Row } from './Group'
import { Icon } from './Icon'
import type { IconName } from './icons'
import { Text } from './Text'
import { useColors } from './theme'

type Props<T extends string> = {
  label: string
  icon?: IconName
  value: T
  options: { value: T; label: string }[]
  onChange: (value: T) => void
}

/** A row whose value opens a native menu. */
export function Choice<T extends string>({ label, icon, value, options, onChange }: Props<T>) {
  const colors = useColors()
  const current = options.find((o) => o.value === value)?.label ?? ''
  return (
    <Row
      label={label}
      icon={icon}
      trailing={
        <MenuView
          actions={options.map((o) => ({ id: o.value, title: o.label, state: o.value === value ? 'on' : 'off' }))}
          onPressAction={({ nativeEvent }) => {
            const next = options.find((o) => o.value === nativeEvent.event)
            if (next) onChange(next.value)
          }}
        >
          <View style={styles.value} accessible accessibilityRole="button" accessibilityLabel={`${label}, ${current}`}>
            <Text color="muted" numberOfLines={1}>
              {current}
            </Text>
            <Icon name="choose" size={13} color={colors.faint} weight="semibold" />
          </View>
        </MenuView>
      }
    />
  )
}

const styles = StyleSheet.create({ value: { flexDirection: 'row', alignItems: 'center', gap: 6, minHeight: 32 } })
