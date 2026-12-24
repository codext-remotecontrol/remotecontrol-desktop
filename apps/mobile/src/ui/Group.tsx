import { Children, Fragment, isValidElement, type ReactNode } from 'react'
import { Pressable, StyleSheet, View } from 'react-native'

import { Icon } from './Icon'
import type { IconName } from './icons'
import { Text } from './Text'
import { type Colors, useColors } from './theme'

export function GroupTitle({ children }: { children: string }) {
  return (
    <Text kind="footnote" color="muted" accessibilityRole="header" style={styles.title}>
      {children}
    </Text>
  )
}

/** A block of rows, as in the system's settings. */
export function Group({ title, footer, children }: { title?: string; footer?: string; children: ReactNode }) {
  const colors = useColors()
  const rows = Children.toArray(children).filter(isValidElement)
  return (
    <View>
      {title && <GroupTitle>{title}</GroupTitle>}
      <View style={[styles.group, { backgroundColor: colors.card }]}>
        {rows.map((row, i) => (
          <Fragment key={row.key}>
            {i > 0 && <View style={[styles.separator, { backgroundColor: colors.separator }]} />}
            {row}
          </Fragment>
        ))}
      </View>
      {footer && (
        <Text kind="footnote" color="muted" style={styles.footer}>
          {footer}
        </Text>
      )}
    </View>
  )
}

type RowProps = {
  label: string
  icon?: IconName
  color?: keyof Colors
  value?: string
  detail?: string
  onPress?: () => void
  /** Shows that the row leads to another page. */
  leads?: boolean
  trailing?: ReactNode
  children?: ReactNode
  disabled?: boolean
  accessibilityHint?: string
}

export function Row({
  label,
  icon,
  color = 'text',
  value,
  detail,
  onPress,
  leads,
  trailing,
  children,
  disabled,
  accessibilityHint,
}: RowProps) {
  const colors = useColors()
  const content = (
    <>
      <View style={styles.line}>
        {icon && (
          <View style={styles.icon}>
            <Icon name={icon} size={21} color={colors[color]} />
          </View>
        )}
        <View style={styles.labels}>
          <Text color={color}>{label}</Text>
          {detail && (
            <Text kind="footnote" color="muted">
              {detail}
            </Text>
          )}
        </View>
        {value !== undefined && (
          <Text color="muted" numberOfLines={1} style={styles.value}>
            {value}
          </Text>
        )}
        {trailing}
        {leads && <Icon name="chevron" size={14} color={colors.faint} weight="semibold" />}
      </View>
      {children}
    </>
  )
  if (!onPress) return <View style={[styles.row, disabled && styles.disabled]}>{content}</View>
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={value === undefined ? label : `${label}, ${value}`}
      accessibilityHint={accessibilityHint}
      accessibilityState={{ disabled: !!disabled }}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [styles.row, pressed && { backgroundColor: colors.press }, disabled && styles.disabled]}
    >
      {content}
    </Pressable>
  )
}

const styles = StyleSheet.create({
  title: { marginLeft: 18, marginBottom: 7, fontWeight: '500' },
  footer: { marginHorizontal: 18, marginTop: 7 },
  group: { borderRadius: 24, borderCurve: 'continuous', overflow: 'hidden' },
  separator: { height: StyleSheet.hairlineWidth, marginHorizontal: 18 },
  row: { minHeight: 52, paddingHorizontal: 18, paddingVertical: 10, justifyContent: 'center' },
  line: { flexDirection: 'row', alignItems: 'center', gap: 12, minHeight: 32 },
  icon: { width: 26, alignItems: 'center' },
  labels: { flexShrink: 1, flexGrow: 1 },
  value: { flexShrink: 1, textAlign: 'right' },
  disabled: { opacity: 0.4 },
})
