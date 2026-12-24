import { useRouter } from 'expo-router'
import { Alert, ScrollView, StyleSheet, View } from 'react-native'

import { type HostInfo, Mod, type Quality, RemoteEngine } from '@/engine'
import { t } from '@/i18n'
import { duration } from '@/lib/time'
import { ActionTile } from '@/session/ActionTile'
import { command, sendClipboard, setQuality, setSound, shareScreenshot, toggleRecording } from '@/session/controller'
import { atLoginScreen } from '@/session/covering'
import type { Stats } from '@/session/state'
import { useSession, useSessionName } from '@/session/store'
import { useNow } from '@/session/useNow'
import { Group, GroupTitle, Row } from '@/ui/Group'
import { Segmented } from '@/ui/Segmented'
import { SheetHeader } from '@/ui/SheetHeader'
import { Text } from '@/ui/Text'
import { Toggle } from '@/ui/Toggle'
import { GUTTER, SHEET_WIDTH } from '@/ui/theme'
import { useSheetPadding } from '@/ui/useSheetPadding'

/** Only changes are sent: on a still screen the frame rate says nothing. */
const statsLine = ({ path, rttMs, fps }: Stats) =>
  [t(`path.${path}`), `${Math.max(1, Math.round(rttMs))} ms`, ...(fps >= 5 ? [t('more.fps', { n: Math.round(fps) })] : [])].join(', ')

function confirmRestart(name: string, host: HostInfo) {
  const notes = [t('restart.body')]
  const starts = host.features.includes('autostart')
  if (atLoginScreen(host)) notes.push(...(starts ? [] : [t('restart.diskLocked', { name })]))
  else if (!starts) notes.push(t('restart.noAutostart', { name }))
  else if (host.authMode !== 'permanent-password') notes.push(t('restart.approval', { name }))
  Alert.alert(t('restart.title', { name }), notes.join(' '), [
    { text: t('common.cancel'), style: 'cancel' },
    { text: t('restart.confirm'), style: 'destructive', onPress: () => command({ t: 'restart' }) },
  ])
}

export default function More() {
  const router = useRouter()
  const paddingBottom = useSheetPadding()
  const name = useSessionName()
  const { host, permissions, stats, quality, sound, unread, recording, status, handle, zoomed } = useSession()
  const now = useNow(!!recording)
  const off = status !== 'connected' || !host
  const control = !!permissions?.control
  const loginScreen = atLoginScreen(host)

  /** Closes the sheet first, so that the result shows on the picture. */
  const close = (action: () => void) => () => {
    router.back()
    action()
  }

  return (
    <ScrollView alwaysBounceVertical={false} contentContainerStyle={{ paddingBottom }}>
      <SheetHeader title={name} subtitle={stats ? statsLine(stats) : undefined} />
      <View style={styles.body}>
        <View style={styles.tiles}>
          <ActionTile
            icon="files"
            label={t('more.files')}
            disabled={off || !permissions?.files}
            onPress={() => router.replace('/session/files')}
            testID="files"
          />
          <ActionTile
            icon="clipboard"
            label={t('more.clipboard')}
            disabled={off || !permissions?.clipboard}
            onPress={close(() => void sendClipboard(false))}
            testID="clipboard"
          />
          <ActionTile
            icon="chat"
            label={t('more.chat')}
            badge={unread > 0 ? String(unread) : undefined}
            disabled={off || loginScreen}
            onPress={() => router.replace('/session/chat')}
            testID="chat"
          />
          <ActionTile
            icon="screenshot"
            label={t('more.screenshot')}
            disabled={off}
            onPress={() => void shareScreenshot()}
            testID="screenshot"
          />
          <ActionTile
            icon={recording ? 'stop' : 'record'}
            label={recording ? duration(now - recording.startedAt) : t('more.record')}
            active={!!recording}
            disabled={off && !recording}
            onPress={toggleRecording}
            testID="record"
          />
          <ActionTile
            icon="lock"
            label={t('more.lock')}
            disabled={off || !control || !host.features.includes('lock')}
            onPress={close(() => command({ t: 'lock-screen' }))}
            testID="lock"
          />
        </View>
        {loginScreen && (
          <Text kind="footnote" color="muted" center>
            {t('more.loginScreen', { name })}
          </Text>
        )}
        <View>
          <GroupTitle>{t('more.quality')}</GroupTitle>
          <Segmented<Quality>
            label={t('more.quality')}
            value={quality}
            options={[
              { value: 'speed', label: t('quality.speed') },
              { value: 'balanced', label: t('quality.balanced') },
              { value: 'quality', label: t('quality.quality') },
            ]}
            onChange={setQuality}
          />
        </View>
        <Group>
          <Row
            icon="sound"
            label={t('more.sound')}
            disabled={off || !permissions?.audio}
            trailing={
              <Toggle
                value={sound}
                disabled={off || !permissions?.audio}
                onValueChange={setSound}
                label={t('more.sound')}
              />
            }
          />
          {zoomed && (
            <Row
              icon="zoomOut"
              label={t('more.zoomOut')}
              onPress={close(() => useSession.setState((s) => ({ zoomResets: s.zoomResets + 1 })))}
            />
          )}
          <Row icon="gestures" label={t('more.gestures')} onPress={() => router.replace('/session/gestures')} />
          {host?.os === 'windows' && (
            <Row
              icon="keyboard"
              label={t('more.cad')}
              disabled={off || !control}
              onPress={close(() => handle && RemoteEngine.tapKey(handle, Mod.ctrl | Mod.alt, 'Delete'))}
            />
          )}
          {host?.features.includes('restart') && (
            <Row
              icon="restart"
              label={t('more.restart')}
              color="destructive"
              disabled={off || !control}
              onPress={close(() => confirmRestart(name, host))}
            />
          )}
        </Group>
      </View>
    </ScrollView>
  )
}

const styles = StyleSheet.create({
  body: {
    width: '100%',
    maxWidth: SHEET_WIDTH,
    alignSelf: 'center',
    paddingHorizontal: GUTTER,
    paddingTop: 6,
    gap: 16,
  },
  tiles: { flexDirection: 'row', flexWrap: 'wrap', gap: 10 },
})
