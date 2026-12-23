import { MenuView } from '@expo/ui/community/menu'
import { getDocumentAsync } from 'expo-document-picker'
import { launchImageLibraryAsync, UIImagePickerPreferredAssetRepresentationMode as Format } from 'expo-image-picker'
import { StyleSheet, View } from 'react-native'

import { t } from '@/i18n'
import { toPath } from '@/lib/paths'
import { toast } from '@/state/toast'
import { Icon } from '@/ui/Icon'
import { useColors } from '@/ui/theme'

import { command } from './controller'
import { toOutbox } from './outbox'
import { useSession } from './store'

async function pickPhotos(): Promise<string[]> {
  const mac = useSession.getState().host?.os === 'macos'
  const result = await launchImageLibraryAsync({
    mediaTypes: ['images', 'videos'],
    allowsMultipleSelection: true,
    quality: 1,
    // Only a Mac opens HEIC pictures without extra software.
    preferredAssetRepresentationMode: mac ? Format.Current : Format.Compatible,
  })
  return result.canceled ? [] : result.assets.map((a) => toOutbox(a.uri, a.fileName))
}

async function pickFiles(): Promise<string[]> {
  const result = await getDocumentAsync({ multiple: true, copyToCacheDirectory: true })
  return result.canceled ? [] : result.assets.map((a) => toOutbox(a.uri, a.name))
}

const LOSS_SHOWS_MS = 300
const RECONNECT_WAIT_MS = 30_000

/** Android stops the app while a picker is in front of it, and after a while that costs the connection. */
async function connectedAgain(): Promise<boolean> {
  // It turns out a moment after the app is back.
  await new Promise((resolve) => setTimeout(resolve, LOSS_SHOWS_MS))
  if (useSession.getState().status === 'connected') return true
  toast(t('session.reconnecting'))
  return new Promise((resolve) => {
    const finish = (connected: boolean) => {
      unsubscribe()
      clearTimeout(timer)
      resolve(connected)
    }
    const unsubscribe = useSession.subscribe(({ status }) => status === 'connected' && finish(true))
    const timer = setTimeout(() => finish(false), RECONNECT_WAIT_MS)
  })
}

/** Sends photos or files into the folder that is open. */
export function UploadMenu({ folder }: { folder: string | null }) {
  const colors = useColors()
  const send = async (pick: () => Promise<string[]>) => {
    try {
      const paths = (await pick()).map(toPath)
      if (paths.length === 0 || !folder) return
      if (await connectedAgain()) command({ t: 'send-files', paths, destDir: folder })
      else toast(t('toast.failed'))
    } catch {
      toast(t('toast.failed'))
    }
  }
  return (
    <MenuView
      actions={[
        { id: 'photos', title: t('files.sendPhotos'), image: 'photo.on.rectangle' },
        { id: 'files', title: t('files.sendFiles'), image: 'folder' },
      ]}
      onPressAction={({ nativeEvent }) => void send(nativeEvent.event === 'photos' ? pickPhotos : pickFiles)}
    >
      <View
        accessible
        accessibilityRole="button"
        accessibilityLabel={t('files.send')}
        testID="send"
        style={[styles.button, { backgroundColor: colors.fill }]}
      >
        <Icon name="add" size={16} weight="bold" color={colors.muted} />
      </View>
    </MenuView>
  )
}

const styles = StyleSheet.create({
  button: { width: 36, height: 36, borderRadius: 18, alignItems: 'center', justifyContent: 'center' },
})
