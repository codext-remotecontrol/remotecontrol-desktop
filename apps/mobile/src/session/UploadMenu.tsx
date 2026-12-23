import { MenuView } from '@expo/ui/community/menu'
import { getDocumentAsync } from 'expo-document-picker'
import { launchImageLibraryAsync } from 'expo-image-picker'
import { StyleSheet, View } from 'react-native'

import { t } from '@/i18n'
import { toPath } from '@/lib/paths'
import { toast } from '@/state/toast'
import { Icon } from '@/ui/Icon'
import { useColors } from '@/ui/theme'

import { command } from './controller'

async function pickPhotos(): Promise<string[]> {
  const result = await launchImageLibraryAsync({
    mediaTypes: ['images', 'videos'],
    allowsMultipleSelection: true,
    quality: 1,
  })
  return result.canceled ? [] : result.assets.map((a) => a.uri)
}

async function pickFiles(): Promise<string[]> {
  const result = await getDocumentAsync({ multiple: true, copyToCacheDirectory: true })
  return result.canceled ? [] : result.assets.map((a) => a.uri)
}

/** Sends photos or files into the folder that is open. */
export function UploadMenu({ folder }: { folder: string | null }) {
  const colors = useColors()
  const send = async (pick: () => Promise<string[]>) => {
    try {
      const paths = (await pick()).map(toPath)
      if (paths.length > 0 && folder) command({ t: 'send-files', paths, destDir: folder })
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
