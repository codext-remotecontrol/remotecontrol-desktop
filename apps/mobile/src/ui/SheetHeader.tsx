import { useRouter } from 'expo-router'
import type { ReactNode } from 'react'
import { StyleSheet, View } from 'react-native'

import { t } from '@/i18n'

import { IconButton } from './IconButton'
import { Text } from './Text'
import { SHEET_WIDTH } from './theme'

type Props = { title: string; subtitle?: string; leading?: ReactNode; trailing?: ReactNode }

export function SheetHeader({ title, subtitle, leading, trailing }: Props) {
  const router = useRouter()
  return (
    <View style={styles.header}>
      <View style={styles.side}>{leading}</View>
      <View style={styles.titles}>
        <Text kind="headline" center numberOfLines={1} accessibilityRole="header" maxFontSizeMultiplier={1.4}>
          {title}
        </Text>
        {subtitle && (
          <Text kind="footnote" color="muted" center numberOfLines={1} tabular maxFontSizeMultiplier={1.4}>
            {subtitle}
          </Text>
        )}
      </View>
      <View style={[styles.side, styles.trailing]}>
        {trailing}
        <IconButton icon="close" label={t('common.close')} filled onPress={() => router.back()} testID="close" />
      </View>
    </View>
  )
}

const styles = StyleSheet.create({
  header: {
    width: '100%',
    maxWidth: SHEET_WIDTH,
    alignSelf: 'center',
    flexDirection: 'row',
    alignItems: 'center',
    paddingHorizontal: 16,
    paddingTop: 18,
    paddingBottom: 10,
    gap: 8,
  },
  side: { flexBasis: 80, flexDirection: 'row', alignItems: 'center', gap: 10 },
  trailing: { justifyContent: 'flex-end' },
  titles: { flex: 1 },
})
