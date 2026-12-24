import { useRouter } from 'expo-router'
import { ScrollView, Share, StyleSheet, View } from 'react-native'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

import { t } from '@/i18n'
import { WEBSITE } from '@/lib/website'
import { Button } from '@/ui/Button'
import { Icon } from '@/ui/Icon'
import { Text } from '@/ui/Text'
import { useColors } from '@/ui/theme'

export function EmptyState() {
  const router = useRouter()
  const colors = useColors()
  const { bottom } = useSafeAreaInsets()
  return (
    <ScrollView alwaysBounceVertical={false} contentContainerStyle={[styles.page, { paddingBottom: 28 + bottom }]}>
      <View style={styles.text}>
        <Icon name="laptop" size={72} color={colors.primary} weight="light" />
        <Text kind="hero" center accessibilityRole="header" style={styles.title}>
          {t('empty.title')}
        </Text>
        <Text color="muted" center>
          {t('empty.body')}
        </Text>
      </View>
      <View style={styles.actions}>
        <Button title={t('empty.scan')} icon="scan" onPress={() => router.push('/scan')} testID="empty-scan" />
        <Button
          title={t('empty.enterId')}
          variant="secondary"
          onPress={() => router.push('/connect')}
          testID="empty-id"
        />
        <Button title={t('empty.share')} variant="plain" onPress={() => void Share.share({ message: WEBSITE })} />
      </View>
    </ScrollView>
  )
}

const styles = StyleSheet.create({
  page: { flexGrow: 1, justifyContent: 'center', alignSelf: 'center', width: '100%', maxWidth: 420, padding: 28, gap: 40 },
  text: { alignItems: 'center', gap: 10 },
  title: { marginTop: 14 },
  actions: { gap: 12 },
})
