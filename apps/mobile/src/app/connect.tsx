import { useRouter } from 'expo-router'
import { useEffect, useState } from 'react'
import { StyleSheet, useWindowDimensions, View } from 'react-native'

import { t } from '@/i18n'
import { formatId, idDigits, idProblem, ID_LENGTH } from '@/lib/id'
import { type ConnectTarget, parsePasted } from '@/lib/links'
import { DEFAULT_RELAY, relayHost } from '@/lib/relay'
import { useOpenSession } from '@/session/open'
import { usePendingLink } from '@/state/pending-link'
import { Button } from '@/ui/Button'
import { digits } from '@/ui/digits'
import { Field } from '@/ui/Field'
import { SheetHeader } from '@/ui/SheetHeader'
import { Text } from '@/ui/Text'
import { Toggle } from '@/ui/Toggle'
import { SHEET_WIDTH } from '@/ui/theme'
import { useSheetPadding } from '@/ui/useSheetPadding'

/** The keyboard would cover the buttons on screens lower than this. */
const LOW_SCREEN = 700

export default function Connect() {
  const router = useRouter()
  const paddingBottom = useSheetPadding()
  const openSession = useOpenSession()
  const pending = usePendingLink((s) => s.target)
  const [target, setTarget] = useState<ConnectTarget>(pending ?? { id: '' })
  const [fromLink] = useState(!!pending)
  const low = useWindowDimensions().height < LOW_SCREEN
  const [remember, setRemember] = useState(true)
  const [typedId, setTypedId] = useState(formatId(target.id))

  useEffect(() => {
    if (!pending) return
    setTarget(pending)
    setTypedId(formatId(pending.id))
    usePendingLink.setState({ target: null })
  }, [pending])

  const changeId = (text: string) => {
    const pasted = /[^\d\s-]/.test(text) ? parsePasted(text) : null
    const id = pasted?.id ?? idDigits(text).slice(0, ID_LENGTH)
    setTarget((old) => pasted ?? { ...old, id })
    // iOS drops a key that arrives while the text is being replaced, so the spaces come with the last digit.
    setTypedId(id.length === ID_LENGTH ? formatId(id) : text.replace(/[^\d\s-]/g, ''))
  }

  const problem = idProblem(target.id)
  const hint =
    problem === 'leading-zero'
      ? t('connect.leadingZero')
      : target.relay && target.relay !== DEFAULT_RELAY
        ? t('connect.via', { relay: relayHost(target.relay) })
        : t('connect.idHint')

  return (
    <View style={{ paddingBottom }}>
      <SheetHeader title={t('connect.title')} />
      <View style={[styles.body, low && styles.low]}>
        <View style={styles.block}>
          <Field
            large
            autoFocus={!fromLink && !low}
            value={typedId}
            onChangeText={changeId}
            placeholder="000 000 000"
            keyboardType={digits}
            onSubmitEditing={() => !problem && openSession(target, remember)}
            autoComplete="off"
            accessibilityLabel={t('connect.id')}
            testID="id"
          />
          <Text kind="footnote" color={problem === 'leading-zero' ? 'destructive' : 'muted'} center>
            {hint}
          </Text>
        </View>
        <View style={styles.block}>
          <Field
            value={target.password ?? ''}
            onChangeText={(password) => setTarget((old) => ({ ...old, password }))}
            placeholder={t('connect.password')}
            secureTextEntry
            autoCapitalize="none"
            autoCorrect={false}
            autoComplete="off"
            textContentType="oneTimeCode"
            returnKeyType="go"
            onSubmitEditing={() => !problem && openSession(target, remember)}
            accessibilityLabel={t('connect.password')}
            accessibilityHint={t('connect.passwordOptional')}
            testID="password"
          />
          {target.password ? (
            <View style={styles.remember}>
              <Text kind="callout">{t('connect.remember')}</Text>
              <Toggle value={remember} onValueChange={setRemember} label={t('connect.remember')} />
            </View>
          ) : (
            <Text kind="footnote" color="muted" center>
              {t('connect.passwordOptional')}
            </Text>
          )}
        </View>
        <View style={styles.actions}>
          <Button
            title={t('common.connect')}
            disabled={problem !== null}
            onPress={() => openSession(target, remember)}
            testID="connect"
          />
          <Button
            title={t('connect.scan')}
            icon="scan"
            variant="secondary"
            onPress={() => router.push('/scan')}
            testID="scan"
          />
        </View>
      </View>
    </View>
  )
}

const styles = StyleSheet.create({
  body: { paddingHorizontal: 20, paddingTop: 10, gap: 20, width: '100%', maxWidth: SHEET_WIDTH, alignSelf: 'center' },
  low: { paddingTop: 4, gap: 14 },
  block: { gap: 9 },
  remember: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    paddingHorizontal: 4,
    minHeight: 36,
  },
  actions: { gap: 10 },
})
