import { useCameraPermissions } from 'expo-camera'
import { useRouter } from 'expo-router'
import { StatusBar } from 'expo-status-bar'
import { useEffect, useRef, useState } from 'react'
import { AppState, Linking, StyleSheet, View } from 'react-native'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

import { QrScanner } from '@/engine'
import { t } from '@/i18n'
import { success } from '@/lib/haptics'
import { parseConnectLink } from '@/lib/links'
import { useOpenSession } from '@/session/open'
import { Button } from '@/ui/Button'
import { Glass } from '@/ui/Glass'
import { IconButton } from '@/ui/IconButton'
import { Text } from '@/ui/Text'
import { ColorOverride, night } from '@/ui/theme'

export default function Scan() {
  const router = useRouter()
  const insets = useSafeAreaInsets()
  const openSession = useOpenSession()
  const [permission, ask, read] = useCameraPermissions()
  const [wrong, setWrong] = useState(false)
  const done = useRef(false)
  const asked = useRef(false)
  const refused = useRef<string | null>(null)

  useEffect(() => {
    if (!permission || permission.granted || !permission.canAskAgain || asked.current) return
    asked.current = true
    void ask()
  }, [permission, ask])

  useEffect(() => {
    // Back from the system's settings, where the camera may be allowed now.
    const subscription = AppState.addEventListener('change', (state) => state === 'active' && void read())
    return () => subscription.remove()
  }, [read])

  const scanned = (data: string) => {
    if (done.current || data === refused.current) return
    const target = parseConnectLink(data)
    setWrong(!target)
    if (!target) return
    done.current = true
    success()
    openSession(target, true, () => {
      refused.current = data
      done.current = false
    })
  }

  const denied = permission && !permission.granted && (asked.current || !permission.canAskAgain)

  return (
    <ColorOverride value={night}>
      <StatusBar style="light" />
      <View style={styles.page}>
        {permission?.granted && <QrScanner style={StyleSheet.absoluteFill} onCode={scanned} />}
        <View style={[styles.top, { paddingTop: Math.max(insets.top, 16) }]}>
          <Glass style={styles.round}>
            <IconButton icon="close" size={18} label={t('common.close')} onPress={() => router.back()} testID="close" />
          </Glass>
        </View>
        {denied ? (
          <View style={styles.denied}>
            <Text center>{t('scan.denied')}</Text>
            <Button title={t('scan.openSettings')} onPress={() => void Linking.openSettings()} />
            <Button title={t('empty.enterId')} variant="secondary" onPress={() => router.dismissTo('/connect')} />
          </View>
        ) : (
          <>
            <View style={styles.frame} pointerEvents="none" />
            <Glass style={[styles.hint, { marginBottom: insets.bottom + 28 }]}>
              <Text kind="callout" center accessibilityLiveRegion="polite">
                {t(wrong ? 'scan.wrong' : 'scan.hint')}
              </Text>
            </Glass>
          </>
        )}
      </View>
    </ColorOverride>
  )
}

const styles = StyleSheet.create({
  page: { flex: 1, backgroundColor: '#000000', alignItems: 'center', justifyContent: 'space-between' },
  top: { width: '100%', flexDirection: 'row', paddingHorizontal: 16 },
  round: { borderRadius: 22, overflow: 'hidden' },
  frame: {
    width: 250,
    height: 250,
    borderRadius: 36,
    borderCurve: 'continuous',
    borderWidth: 3,
    borderColor: 'rgba(255,255,255,0.9)',
  },
  hint: {
    borderRadius: 26,
    borderCurve: 'continuous',
    paddingHorizontal: 20,
    paddingVertical: 14,
    marginHorizontal: 24,
    maxWidth: 420,
    overflow: 'hidden',
  },
  denied: { position: 'absolute', top: 0, bottom: 0, left: 32, right: 32, justifyContent: 'center', gap: 14 },
})
