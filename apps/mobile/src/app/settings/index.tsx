import Slider from '@expo/ui/community/slider'
import * as Clipboard from 'expo-clipboard'
import Constants from 'expo-constants'
import { useRouter } from 'expo-router'
import {
  AuthenticationType,
  authenticateAsync,
  getEnrolledLevelAsync,
  SecurityLevel,
  supportedAuthenticationTypesAsync,
} from 'expo-local-authentication'
import { openBrowserAsync } from 'expo-web-browser'
import { useEffect, useState } from 'react'
import { Alert, Platform, StyleSheet, TextInput } from 'react-native'

import { RemoteEngine } from '@/engine'
import { t } from '@/i18n'
import type { MessageKey } from '@/i18n/en'
import { relayHost } from '@/lib/relay'
import { PRIVACY, SOURCE, WEBSITE } from '@/lib/website'
import { changeAppearance } from '@/state/appearance'
import { changeSettings, isTablet, type Settings, useSettings } from '@/state/settings'
import { toast } from '@/state/toast'
import { Choice } from '@/ui/Choice'
import { Group, Row } from '@/ui/Group'
import { Page } from '@/ui/Page'
import { Toggle } from '@/ui/Toggle'
import { useColors } from '@/ui/theme'

/** iPads have no haptic motor. */
const canVibrate = !(isTablet && Platform.OS === 'ios')

type FlagName = { [K in keyof Settings]: Settings[K] extends boolean ? K : never }[keyof Settings]

function Flag({ name, label }: { name: FlagName; label: MessageKey }) {
  const value = useSettings((s) => s[name])
  return (
    <Row
      label={t(label)}
      trailing={<Toggle value={value} onValueChange={(on) => void changeSettings({ [name]: on })} label={t(label)} />}
    />
  )
}

function Speed({ name, label }: { name: 'pointerSpeed' | 'scrollSpeed'; label: MessageKey }) {
  const colors = useColors()
  const [initial] = useState(() => useSettings.getState()[name])
  return (
    <Row label={t(label)}>
      <Slider
        value={initial}
        minimumValue={0.5}
        maximumValue={2.5}
        minimumTrackTintColor={colors.primary}
        thumbTintColor={Platform.OS === 'android' ? colors.primary : undefined}
        onValueChange={(value) => changeSettings({ [name]: Math.round(value * 20) / 20 })}
        accessibilityLabel={t(label)}
        style={styles.slider}
      />
    </Row>
  )
}

function DeviceName() {
  const colors = useColors()
  const saved = useSettings((s) => s.deviceName)
  const [name, setName] = useState(saved)
  const save = () => {
    const deviceName = name.trim() || saved
    setName(deviceName)
    changeSettings({ deviceName })
  }
  return (
    <Row
      label={t('settings.deviceName')}
      trailing={
        <TextInput
          value={name}
          onChangeText={setName}
          onEndEditing={save}
          maxLength={60}
          returnKeyType="done"
          autoCorrect={false}
          accessibilityLabel={t('settings.deviceName')}
          style={[styles.name, { color: colors.muted }]}
          testID="device-name"
        />
      }
    />
  )
}

function LockToggle() {
  const on = useSettings((s) => s.appLock)
  const [label, setLabel] = useState<MessageKey>('settings.lock.other')

  useEffect(() => {
    if (Platform.OS !== 'ios') return
    void supportedAuthenticationTypesAsync().then((types) => {
      if (types.includes(AuthenticationType.FACIAL_RECOGNITION)) setLabel('settings.lock.face')
      else if (types.includes(AuthenticationType.FINGERPRINT)) setLabel('settings.lock.touch')
    })
  }, [])

  const change = async (next: boolean) => {
    if (next && (await getEnrolledLevelAsync()) === SecurityLevel.NONE) return Alert.alert(t('settings.lockFailed'))
    const result = await authenticateAsync({ promptMessage: t('lock.prompt'), cancelLabel: t('common.cancel') })
    if (result.success) changeSettings({ appLock: next })
  }
  return (
    <Row
      label={t(label)}
      trailing={<Toggle value={on} onValueChange={(next) => void change(next)} label={t(label)} testID="app-lock" />}
    />
  )
}

export default function SettingsPage() {
  const router = useRouter()
  const s = useSettings()
  const fingerprint = RemoteEngine.fingerprint()
  const link = (url: string) => () => void openBrowserAsync(url)

  return (
    <Page>
      <Group footer={t('settings.deviceNameHint')}>
        <DeviceName />
      </Group>

      <Group title={t('settings.control')}>
        <Choice
          label={t('settings.pointerMode')}
          value={s.pointerMode}
          options={[
            { value: 'trackpad', label: t('bar.trackpad') },
            { value: 'touch', label: t('bar.touch') },
          ]}
          onChange={(pointerMode) => changeSettings({ pointerMode })}
        />
        <Speed name="pointerSpeed" label="settings.pointerSpeed" />
        <Speed name="scrollSpeed" label="settings.scrollSpeed" />
        <Flag name="naturalScrolling" label="settings.naturalScrolling" />
        {canVibrate && <Flag name="haptics" label="settings.haptics" />}
      </Group>

      <Group footer={t('settings.layoutHint')}>
        <Choice
          label={t('settings.layout')}
          value={s.keyboardLayout}
          options={[
            { value: 'us', label: 'QWERTY' },
            { value: 'qwertz', label: 'QWERTZ' },
            { value: 'azerty', label: 'AZERTY' },
          ]}
          onChange={(keyboardLayout) => changeSettings({ keyboardLayout })}
        />
      </Group>

      <Group title={t('settings.session')} footer={t('settings.clipboardHint')}>
        <Choice
          label={t('settings.quality')}
          value={s.quality}
          options={[
            { value: 'speed', label: t('quality.speed') },
            { value: 'balanced', label: t('quality.balanced') },
            { value: 'quality', label: t('quality.quality') },
          ]}
          onChange={(quality) => changeSettings({ quality })}
        />
        <Flag name="sound" label="settings.sound" />
        <Flag name="clipboardSync" label="settings.clipboard" />
      </Group>

      <Group title={t('settings.app')}>
        <Choice
          label={t('settings.appearance')}
          value={s.appearance}
          options={[
            { value: 'system', label: t('settings.appearance.system') },
            { value: 'light', label: t('settings.appearance.light') },
            { value: 'dark', label: t('settings.appearance.dark') },
          ]}
          onChange={changeAppearance}
        />
        <LockToggle />
        <Row
          label={t('settings.server')}
          value={s.relayUrl ? relayHost(s.relayUrl) : t('settings.server.default')}
          leads
          onPress={() => router.push('/settings/server')}
        />
      </Group>

      <Group title={t('settings.about')}>
        <Row label={t('settings.version')} value={Constants.expoConfig?.version} />
        <Row
          label={t('settings.fingerprint')}
          detail={fingerprint}
          onPress={() => void Clipboard.setStringAsync(fingerprint).then(() => toast(t('toast.copied')))}
        />
        <Row label={t('settings.website')} leads onPress={link(WEBSITE)} />
        <Row label={t('settings.source')} leads onPress={link(SOURCE)} />
        <Row label={t('settings.privacy')} leads onPress={link(PRIVACY)} />
        <Row label={t('settings.licences')} leads onPress={() => router.push('/settings/licences')} />
      </Group>
    </Page>
  )
}

const styles = StyleSheet.create({
  slider: { height: 40, width: '100%' },
  name: { flexGrow: 1, flexShrink: 1, textAlign: 'right', fontSize: 17, padding: 0, minHeight: 32 },
})
