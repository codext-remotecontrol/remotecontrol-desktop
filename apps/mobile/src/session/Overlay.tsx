import { useState } from 'react'
import { ActivityIndicator, StyleSheet, View } from 'react-native'
import Animated, { FadeIn, FadeOut } from 'react-native-reanimated'

import { RemoteEngine } from '@/engine'
import { canWake, wake } from '@/home/menu'
import { t } from '@/i18n'
import { Button } from '@/ui/Button'
import { digits } from '@/ui/digits'
import { Field } from '@/ui/Field'
import { Glass } from '@/ui/Glass'
import { Text } from '@/ui/Text'
import { Toggle } from '@/ui/Toggle'

import { askThere, command, reconnect, retryWithPassword, trustNewKey } from './controller'
import { Backdrop } from './LastPicture'
import type { Overlay as OverlayState } from './covering'
import { Panel } from './Panel'
import { useSession, useSessionComputer, useSessionName } from './store'

export function Overlay({ overlay, onLeave }: { overlay: OverlayState; onLeave: () => void }) {
  if (overlay.kind === 'none' || overlay.kind === 'pill') return null
  return (
    <>
      <Backdrop delayed={overlay.kind === 'connecting'} />
      <Message overlay={overlay} onLeave={onLeave} />
    </>
  )
}

type MessageState = Exclude<OverlayState, { kind: 'none' | 'pill' }>

function Message({ overlay, onLeave }: { overlay: MessageState; onLeave: () => void }) {
  const name = useSessionName()
  const cancel = <Button title={t('common.cancel')} variant="secondary" onPress={onLeave} testID="cancel" />
  switch (overlay.kind) {
    case 'connecting':
      return <Connecting name={name} cancel={cancel} />
    case 'approval':
      return (
        <Panel key="approval" title={t('session.approvalTitle')} body={t('session.approvalBody')} actions={cancel}>
          <Text
            style={styles.sas}
            center
            tabular
            maxFontSizeMultiplier={1.2}
            numberOfLines={1}
            adjustsFontSizeToFit
            accessibilityLabel={overlay.sas.split('').join(' ')}
          >
            {`${overlay.sas.slice(0, 3)} ${overlay.sas.slice(3)}`}
          </Text>
        </Panel>
      )
    case 'code':
      return <AuthenticatorCode key={overlay.prompt} name={name} wrong={overlay.wrong} cancel={cancel} />
    case 'password':
      return <Password key={String(overlay.wrong)} name={name} wrong={overlay.wrong} cancel={cancel} />
    case 'restarting':
      return (
        <Panel key="restarting" title={name} body={t('session.restartingBody')} actions={cancel}>
          <Progress text={t('session.restarting')} />
        </Panel>
      )
    case 'changed-key':
      return <ChangedKey name={name} cancel={cancel} />
    case 'closed':
      return <Closed code={overlay.code} canRetry={overlay.canRetry} name={name} onLeave={onLeave} />
  }
}

function Progress({ text }: { text: string }) {
  return (
    <View style={styles.progress}>
      <ActivityIndicator color="rgba(255,255,255,0.7)" />
      <Text kind="callout" color="muted">
        {text}
      </Text>
    </View>
  )
}

function Connecting({ name, cancel }: { name: string; cancel: React.ReactNode }) {
  const status = useSession((s) => s.status)
  const text =
    status === 'handshaking'
      ? t('session.securing')
      : status === 'connected'
        ? t('session.picture')
        : t('session.connecting')
  return (
    <Panel key="connecting" title={name} delayed actions={cancel}>
      <Progress text={text} />
    </Panel>
  )
}

function AuthenticatorCode({ name, wrong, cancel }: { name: string; wrong: boolean; cancel: React.ReactNode }) {
  const [code, setCode] = useState('')
  const [trust, setTrust] = useState(false)
  const [sent, setSent] = useState(false)
  const submit = (value: string) => {
    if (value.length !== 6 || sent) return
    setSent(true)
    command({ t: 'second-factor', code: value, trust })
  }
  return (
    <Panel
      title={t('session.codeTitle')}
      body={wrong ? t('session.codeWrong') : t('session.codeBody', { name })}
      actions={
        <>
          <Button
            title={t('session.continue')}
            disabled={code.length !== 6}
            busy={sent}
            onPress={() => submit(code)}
            testID="submit"
          />
          {cancel}
        </>
      }
    >
      <Field
        large
        autoFocus
        value={code.length > 3 ? `${code.slice(0, 3)} ${code.slice(3)}` : code}
        onChangeText={(text) => setCode(text.replace(/\D/g, '').slice(0, 6))}
        placeholder="000 000"
        keyboardType={digits}
        onSubmitEditing={() => submit(code)}
        keyboardAppearance="dark"
        textContentType="oneTimeCode"
        autoComplete="one-time-code"
        accessibilityLabel={t('session.codeLabel')}
        style={styles.field}
        testID="code"
      />
      <Option label={t('session.codeTrust')} value={trust} onChange={setTrust} />
    </Panel>
  )
}

function Password({ name, wrong, cancel }: { name: string; wrong: boolean; cancel: React.ReactNode }) {
  const [password, setPassword] = useState('')
  const [remember, setRemember] = useState(true)
  const code = wrong ? 'wrong-password' : 'password-required'
  const submit = () => password && retryWithPassword(password, remember)
  return (
    <Panel
      title={t(`closed.${code}.title`)}
      body={t(`closed.${code}.body`, { name })}
      actions={
        <>
          <Button title={t('common.connect')} disabled={!password} onPress={submit} testID="submit" />
          {wrong && <Button title={t('session.askThere')} variant="secondary" onPress={askThere} />}
          {cancel}
        </>
      }
    >
      <Field
        autoFocus
        value={password}
        onChangeText={setPassword}
        placeholder={t('connect.password')}
        secureTextEntry
        autoCapitalize="none"
        autoCorrect={false}
        autoComplete="off"
        textContentType="oneTimeCode"
        keyboardAppearance="dark"
        returnKeyType="go"
        onSubmitEditing={submit}
        accessibilityLabel={t('connect.password')}
        style={styles.field}
        testID="password"
      />
      <Option label={t('connect.remember')} value={remember} onChange={setRemember} />
    </Panel>
  )
}

function Option({ label, value, onChange }: { label: string; value: boolean; onChange: (on: boolean) => void }) {
  return (
    <View style={styles.option}>
      <Text kind="callout" style={styles.optionLabel}>
        {label}
      </Text>
      <Toggle value={value} onValueChange={onChange} label={label} />
    </View>
  )
}

function ChangedKey({ name, cancel }: { name: string; cancel: React.ReactNode }) {
  const [details, setDetails] = useState(false)
  const id = useSession((s) => s.deviceId)
  const handle = useSession((s) => s.handle)
  const before = id ? RemoteEngine.hostFingerprint(id) : null
  const now = handle ? RemoteEngine.offeredFingerprint(handle) : null
  return (
    <Panel
      key="changed-key"
      title={t('closed.host-key-changed.title', { name })}
      body={t('closed.host-key-changed.body')}
      actions={
        <>
          {cancel}
          <Button title={t('key.changed.trust')} variant="destructive" onPress={trustNewKey} testID="trust" />
        </>
      }
    >
      {details ? (
        <View style={styles.fingerprints}>
          <Fingerprint label={t('key.changed.before')} value={before} />
          <Fingerprint label={t('key.changed.now')} value={now} />
        </View>
      ) : (
        <Button title={t('key.changed.details')} variant="plain" onPress={() => setDetails(true)} testID="details" />
      )}
    </Panel>
  )
}

function Fingerprint({ label, value }: { label: string; value: string | null }) {
  if (!value) return null
  return (
    <View>
      <Text kind="footnote" color="muted">
        {label}
      </Text>
      <Text kind="callout" selectable style={styles.fingerprint}>
        {value}
      </Text>
    </View>
  )
}

type ClosedProps = {
  code: Extract<OverlayState, { kind: 'closed' }>['code']
  canRetry: boolean
  name: string
  onLeave: () => void
}

function Closed({ code, canRetry, name, onLeave }: ClosedProps) {
  const seen = useSession((s) => s.seen)
  const computer = useSessionComputer()
  return (
    <Panel
      key={code}
      title={t(`closed.${code}.title`, { name })}
      body={t(`closed.${code}.body`, { name })}
      actions={
        <>
          {code === 'offline' && computer && canWake(computer) && (
            <Button title={t('session.wake')} variant="secondary" onPress={() => void wake(computer)} />
          )}
          {canRetry && (
            <Button title={t(seen ? 'session.reconnect' : 'common.retry')} onPress={reconnect} testID="retry" />
          )}
          <Button title={t('common.close')} variant="secondary" onPress={onLeave} testID="cancel" />
        </>
      }
    />
  )
}

/** Tells about a short interruption without taking the picture away. */
export function StatusPill({ reason, top }: { reason: 'reconnecting' | 'switching'; top: number }) {
  return (
    <Animated.View
      entering={FadeIn.duration(200).delay(250)}
      exiting={FadeOut.duration(150)}
      pointerEvents="none"
      style={[styles.pillPlace, { top }]}
    >
      <Glass style={styles.pill}>
        <ActivityIndicator size="small" color="#ffffff" />
        <Text kind="callout" style={styles.pillText} accessibilityLiveRegion="polite">
          {t(`session.${reason}`)}
        </Text>
      </Glass>
    </Animated.View>
  )
}

const styles = StyleSheet.create({
  progress: { flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: 10, minHeight: 24 },
  sas: { fontSize: 58, lineHeight: 70, fontWeight: '600', letterSpacing: 2, marginTop: 18 },
  field: { marginTop: 14 },
  option: { flexDirection: 'row', alignItems: 'center', gap: 12, minHeight: 44, paddingHorizontal: 4 },
  optionLabel: { flex: 1 },
  fingerprints: { gap: 12, marginTop: 14 },
  fingerprint: { fontFamily: process.env.EXPO_OS === 'ios' ? 'Menlo' : 'monospace', fontSize: 14 },
  pillPlace: { position: 'absolute', left: 0, right: 0, alignItems: 'center' },
  pill: { flexDirection: 'row', alignItems: 'center', gap: 10, borderRadius: 22, paddingHorizontal: 18, height: 44 },
  pillText: { fontWeight: '500', color: '#ffffff' },
})
