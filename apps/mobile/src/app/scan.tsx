import { CameraView, useCameraPermissions } from 'expo-camera'
import { useRouter } from 'expo-router'
import { StatusBar } from 'expo-status-bar'
import { useEffect, useRef, useState } from 'react'
import { Linking, StyleSheet, View } from 'react-native'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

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
  const [permission, ask] = useCameraPermissions()
  const [torch, setTorch] = useState(false)
  const [wrong, setWrong] = useState(false)
  const done = useRef(false)

  useEffect(() => {
    if (permission && !permission.granted && permission.canAskAgain) void ask()
  }, [permission, ask])

  const read = (data: string) => {
    if (done.current) return
    const target = parseConnectLink(data)
    setWrong(!target)
    if (!target) return
    done.current = true
    success()
    openSession(target)
  }

  const denied = permission && !permission.granted && !permission.canAskAgain

  return (
    <ColorOverride value={night}>
      <StatusBar style="light" />
      <View style={styles.page}>
        {permission?.granted && (
          <CameraView
            style={StyleSheet.absoluteFill}
            enableTorch={torch}
            barcodeScannerSettings={{ barcodeTypes: ['qr'] }}
            onBarcodeScanned={({ data }) => read(data)}
          />
        )}
        <View style={[styles.top, { paddingTop: Math.max(insets.top, 16) }]}>
          <Glass style={styles.round}>
            <IconButton icon="close" size={18} label={t('common.close')} onPress={() => router.back()} testID="close" />
          </Glass>
          {permission?.granted && (
            <Glass style={styles.round}>
              <IconButton icon="torch" size={18} label={t('scan.torch')} onPress={() => setTorch((on) => !on)} />
            </Glass>
          )}
        </View>
        {denied ? (
          <View style={styles.denied}>
            <Text center>{t('scan.denied')}</Text>
            <Button title={t('scan.openSettings')} onPress={() => void Linking.openSettings()} />
            <Button title={t('empty.enterId')} variant="secondary" onPress={() => router.replace('/connect')} />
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
  top: { width: '100%', flexDirection: 'row', justifyContent: 'space-between', paddingHorizontal: 16 },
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
