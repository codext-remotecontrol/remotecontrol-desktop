import { Stack, useRouter } from 'expo-router'
import { FlatList, RefreshControl, StyleSheet, useWindowDimensions, View } from 'react-native'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

import { ComputerCard } from '@/home/ComputerCard'
import { EmptyState } from '@/home/EmptyState'
import { PasswordHint } from '@/home/PasswordHint'
import { t } from '@/i18n'
import { useComputers } from '@/state/computers'
import { usePresence, usePresencePolling } from '@/state/presence'
import { headerButtons } from '@/ui/header'
import { Text } from '@/ui/Text'
import { GUTTER } from '@/ui/theme'

const GAP = 16
const MIN_CARD = 280
/** From here on two small cards beside each other find a computer faster than one long list. */
const MANY = 4

function useColumns(count: number): number {
  const { width, fontScale } = useWindowDimensions()
  const { left, right } = useSafeAreaInsets()
  const wide = Math.floor((width - left - right - 2 * GUTTER + GAP) / (MIN_CARD + GAP))
  if (wide >= 2) return Math.min(wide, 4)
  return count >= MANY && fontScale < 1.3 ? 2 : 1
}

export default function Home() {
  const router = useRouter()
  const insets = useSafeAreaInsets()
  const { width } = useWindowDimensions()
  const computers = useComputers((s) => s.computers)
  const reachable = usePresence((s) => s.reachable)
  const { refreshing, refresh } = usePresencePolling()
  const columns = useColumns(computers.length)
  const empty = computers.length === 0
  const compact = width / columns < MIN_CARD

  return (
    <>
      <Stack.Screen
        options={{
          title: empty ? '' : t('home.title'),
          ...headerButtons([
            { icon: 'settings', label: t('home.settings'), onPress: () => router.push('/settings') },
            { icon: 'add', label: t('home.add'), onPress: () => router.push('/connect') },
          ]),
        }}
      />
      {empty ? (
        <EmptyState />
      ) : (
        <FlatList
          key={columns}
          data={computers}
          numColumns={columns}
          keyExtractor={(c) => c.id}
          renderItem={({ item }) => (
            <View style={{ width: `${100 / columns}%`, padding: GAP / 2 }}>
              <ComputerCard computer={item} compact={compact} />
            </View>
          )}
          contentInsetAdjustmentBehavior="automatic"
          contentContainerStyle={{
            paddingLeft: insets.left + GUTTER - GAP / 2,
            paddingRight: insets.right + GUTTER - GAP / 2,
            paddingBottom: insets.bottom + 24,
          }}
          refreshControl={<RefreshControl refreshing={refreshing} onRefresh={refresh} />}
          ListHeaderComponent={
            <View style={styles.notes}>
              {!reachable && (
                <Text kind="footnote" color="muted">
                  {t('home.unreachable')}
                </Text>
              )}
              <PasswordHint />
            </View>
          }
        />
      )}
    </>
  )
}

const styles = StyleSheet.create({ notes: { gap: 10, paddingHorizontal: GAP / 2 } })
