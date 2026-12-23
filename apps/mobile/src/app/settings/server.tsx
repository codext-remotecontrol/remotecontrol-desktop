import { useState } from 'react'
import { StyleSheet, View } from 'react-native'

import { RemoteEngine } from '@/engine'
import { t } from '@/i18n'
import { normalizeRelay } from '@/lib/relay'
import { changeSettings, useSettings } from '@/state/settings'
import { Button } from '@/ui/Button'
import { Field } from '@/ui/Field'
import { Page } from '@/ui/Page'
import { Text } from '@/ui/Text'
import { useColors } from '@/ui/theme'

type Result = { ok: boolean; text: string }

export default function Server() {
  const colors = useColors()
  const saved = useSettings((s) => s.relayUrl)
  const [url, setUrl] = useState(saved ?? '')
  const [busy, setBusy] = useState(false)
  const [result, setResult] = useState<Result | null>(null)

  const check = async () => {
    const relayUrl = normalizeRelay(url.includes('://') ? url : `wss://${url.trim()}`)
    if (!relayUrl) return setResult({ ok: false, text: t('settings.server.invalid') })
    setBusy(true)
    const answer = await RemoteEngine.checkRelay(relayUrl).catch(() => ({ ok: false, latencyMs: undefined }))
    setBusy(false)
    if (answer.ok) {
      setUrl(relayUrl)
      changeSettings({ relayUrl })
    }
    setResult({
      ok: answer.ok,
      text: answer.ok ? t('settings.server.ok', { ms: Math.round(answer.latencyMs ?? 0) }) : t('settings.server.fail'),
    })
  }

  const reset = () => {
    setUrl('')
    setResult(null)
    changeSettings({ relayUrl: null })
  }

  return (
    <Page>
      <View style={styles.block}>
        <Field
          value={url}
          onChangeText={(text) => {
            setUrl(text)
            setResult(null)
          }}
          placeholder="wss://relay.example.com"
          accessibilityLabel={t('settings.server.custom')}
          keyboardType="url"
          autoCapitalize="none"
          autoCorrect={false}
          autoComplete="off"
          returnKeyType="go"
          onSubmitEditing={() => void check()}
          style={{ backgroundColor: colors.card }}
          testID="relay"
        />
        <Text
          kind="footnote"
          color={result ? (result.ok ? 'success' : 'destructive') : 'muted'}
          style={styles.note}
          accessibilityLiveRegion="polite"
        >
          {result?.text ?? t('settings.server.hint')}
        </Text>
      </View>
      <View style={styles.block}>
        <Button
          title={t('settings.server.check')}
          busy={busy}
          disabled={!url.trim()}
          onPress={() => void check()}
          testID="check"
        />
        {saved && <Button title={t('settings.server.reset')} variant="secondary" onPress={reset} />}
      </View>
    </Page>
  )
}

const styles = StyleSheet.create({ block: { gap: 10 }, note: { marginHorizontal: 6 } })
