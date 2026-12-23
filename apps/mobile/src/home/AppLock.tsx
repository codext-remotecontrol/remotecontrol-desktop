import { authenticateAsync, getEnrolledLevelAsync, SecurityLevel } from 'expo-local-authentication'
import { router } from 'expo-router'
import { StatusBar } from 'expo-status-bar'
import { useCallback, useEffect, useRef, useState } from 'react'
import { AppState, BackHandler, Modal, Platform, StyleSheet, View } from 'react-native'
import { FullWindowOverlay } from 'react-native-screens'

import { RemoteEngine } from '@/engine'
import { t } from '@/i18n'
import type { MessageKey } from '@/i18n/en'
import { useLock } from '@/state/lock'
import { usePendingLink } from '@/state/pending-link'
import { useSettings } from '@/state/settings'
import { Button } from '@/ui/Button'
import { Icon } from '@/ui/Icon'
import { Text } from '@/ui/Text'
import { useColors } from '@/ui/theme'

/** Covers the app until the owner unlocks it, and its picture in the app switcher. */
export function AppLock() {
  const enabled = useSettings((s) => s.appLock)
  const locked = useLock((s) => s.locked)
  const [covered, setCovered] = useState(false)
  const [problem, setProblem] = useState<MessageKey | null>(null)
  const asking = useRef(false)

  const unlock = useCallback(async () => {
    if (asking.current) return
    asking.current = true
    setProblem(null)
    const result = await authenticateAsync({ promptMessage: t('lock.prompt'), cancelLabel: t('common.cancel') })
    asking.current = false
    if (!result.success) {
      const unprotected = (await getEnrolledLevelAsync()) === SecurityLevel.NONE
      return setProblem(unprotected ? 'settings.lockFailed' : 'lock.title')
    }
    useLock.setState({ locked: false })
    if (usePendingLink.getState().target) router.push('/connect')
  }, [])

  useEffect(() => {
    RemoteEngine.setPrivate?.(enabled)
    if (!enabled) {
      useLock.setState({ locked: false })
      return
    }
    const subscription = AppState.addEventListener('change', (state) => {
      // The Face ID prompt itself makes the app inactive.
      if (asking.current) return
      setCovered(state !== 'active')
      if (state === 'background') useLock.setState({ locked: true })
    })
    return () => subscription.remove()
  }, [enabled])

  const ask = enabled && locked && !covered
  useEffect(() => {
    if (ask) void unlock()
  }, [ask, unlock])

  if (!enabled || (!locked && !covered)) return null
  const cover = <Cover problem={covered ? null : problem} onUnlock={unlock} />
  if (Platform.OS === 'ios') return <FullWindowOverlay>{cover}</FullWindowOverlay>
  // Its own window as well: a keyboard or a screen reader still reaches what a view only covers.
  return (
    <>
      <StatusBar style="auto" />
      {cover}
      <Modal transparent statusBarTranslucent navigationBarTranslucent onRequestClose={() => BackHandler.exitApp()}>
        {cover}
      </Modal>
    </>
  )
}

function Cover({ problem, onUnlock }: { problem: MessageKey | null; onUnlock: () => void }) {
  const colors = useColors()
  return (
    <View
      style={[StyleSheet.absoluteFill, styles.cover, { backgroundColor: colors.background }]}
      accessibilityViewIsModal
    >
      <Icon name="lock" size={34} color={colors.muted} />
      {problem && (
        <>
          <Text kind="headline" center>
            {t(problem)}
          </Text>
          <Button title={t('lock.unlock')} onPress={onUnlock} variant="secondary" />
        </>
      )}
    </View>
  )
}

const styles = StyleSheet.create({ cover: { alignItems: 'center', justifyContent: 'center', gap: 18, padding: 24 } })
