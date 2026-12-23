import { useEffect, useState } from 'react'
import { ActivityIndicator, BackHandler, FlatList, Pressable, StyleSheet, View } from 'react-native'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

import type { DirEntry } from '@/engine'
import { locale, t } from '@/i18n'
import { joinRemote, remoteName } from '@/lib/paths'
import { ago, bytes } from '@/lib/time'
import { command } from '@/session/controller'
import { fileIcon, visibleEntries } from '@/session/remoteFiles'
import { useSession, useSessionName } from '@/session/store'
import { Transfers } from '@/session/Transfers'
import { UploadMenu } from '@/session/UploadMenu'
import { Icon } from '@/ui/Icon'
import { IconButton } from '@/ui/IconButton'
import { SheetHeader } from '@/ui/SheetHeader'
import { Text } from '@/ui/Text'
import { SHEET_WIDTH, useColors } from '@/ui/theme'

/** The computer's name for the home folder. */
const HOME = ''
let requests = 0

function list(path: string): number {
  const req = ++requests
  command({ t: 'list-dir', req, path })
  return req
}

export default function Files() {
  const insets = useSafeAreaInsets()
  const name = useSessionName()
  const listing = useSession((s) => s.listing)
  const transfers = useSession((s) => s.transfers)
  const [parents, setParents] = useState<string[]>([])
  const [folder, setFolder] = useState(HOME)
  const [opened, setOpened] = useState({ folder: HOME, req: Infinity })

  const connected = useSession((s) => s.status === 'connected')
  const uploaded = transfers.filter((x) => x.direction === 'upload' && x.status === 'done').length
  useEffect(() => {
    if (!connected) return
    const req = list(folder)
    // While a folder is read again after an upload the old list stays.
    setOpened((o) => (o.folder === folder && o.req < req ? o : { folder, req }))
  }, [folder, uploaded, connected])

  const shown = listing && opened.folder === folder && listing.req >= opened.req ? listing : null
  const entries = shown && !shown.error ? visibleEntries(shown.entries) : []

  const open = (entry: DirEntry) => {
    if (!shown) return
    const path = joinRemote(shown.path, entry.name)
    if (!entry.isDir) return command({ t: 'fetch-file', path })
    setParents([...parents, folder])
    setFolder(path)
  }
  const back = () => {
    const parent = parents.at(-1)
    if (parent === undefined) return
    setParents(parents.slice(0, -1))
    setFolder(parent)
  }

  useEffect(() => {
    if (parents.length === 0) return
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      back()
      return true
    })
    return () => subscription.remove()
  })

  return (
    // One view for the sheet: with several it would lay out the list over the header.
    <View style={styles.page} collapsable={false}>
      <SheetHeader
        title={folder === HOME ? name : remoteName(folder)}
        leading={
          parents.length > 0 && <IconButton icon="back" filled label={t('common.back')} onPress={back} testID="back" />
        }
        trailing={<UploadMenu folder={shown && !shown.error ? shown.path : null} />}
      />
      <FlatList
        data={entries}
        keyExtractor={(e) => e.name}
        renderItem={({ item }) => <Entry entry={item} onPress={() => open(item)} />}
        style={styles.page}
        contentContainerStyle={[styles.list, { paddingBottom: insets.bottom + 16 }]}
        ListEmptyComponent={
          <View style={styles.empty}>
            {shown ? (
              <Text color="muted">{t(shown.error ? 'files.error' : 'files.empty')}</Text>
            ) : (
              <ActivityIndicator />
            )}
          </View>
        }
      />
      <Transfers transfers={transfers} bottom={Math.max(insets.bottom, 16)} />
    </View>
  )
}

function Entry({ entry, onPress }: { entry: DirEntry; onPress: () => void }) {
  const colors = useColors()
  const modified = ago(entry.modified, Date.now(), locale, t)
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={t(entry.isDir ? 'files.openFolder' : 'files.download', { name: entry.name })}
      onPress={onPress}
      testID={`entry-${entry.name}`}
      style={({ pressed }) => [styles.entry, pressed && { backgroundColor: colors.press }]}
    >
      <View style={styles.icon}>
        <Icon name={fileIcon(entry)} size={24} weight="regular" color={entry.isDir ? colors.primary : colors.muted} />
      </View>
      <View style={styles.text}>
        <Text numberOfLines={1} ellipsizeMode="middle">
          {entry.name}
        </Text>
        <Text kind="footnote" color="muted" numberOfLines={1}>
          {entry.isDir ? modified : `${bytes(entry.size, locale)}, ${modified}`}
        </Text>
      </View>
      <Icon
        name={entry.isDir ? 'chevron' : 'download'}
        size={entry.isDir ? 14 : 20}
        color={entry.isDir ? colors.faint : colors.primary}
      />
    </Pressable>
  )
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  list: { width: '100%', maxWidth: SHEET_WIDTH, alignSelf: 'center', paddingHorizontal: 8, flexGrow: 1 },
  empty: { flexGrow: 1, alignItems: 'center', justifyContent: 'center', paddingVertical: 48 },
  entry: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: 14,
    minHeight: 60,
    paddingHorizontal: 12,
    paddingVertical: 8,
    borderRadius: 16,
    borderCurve: 'continuous',
  },
  icon: { width: 30, alignItems: 'center' },
  text: { flex: 1, gap: 1 },
})
