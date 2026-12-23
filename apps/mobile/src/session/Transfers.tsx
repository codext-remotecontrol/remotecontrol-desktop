import { StyleSheet, View } from 'react-native'

import type { FileTransfer } from '@/engine'
import { locale, t } from '@/i18n'
import { bytes } from '@/lib/time'
import { IconButton } from '@/ui/IconButton'
import { Text } from '@/ui/Text'
import { useColors } from '@/ui/theme'

import { command } from './controller'

const SHOWN = 3
const running = (x: FileTransfer) => x.status === 'active' || x.status === 'waiting'

/** What is on its way right now, and the last one that failed. */
export function Transfers({ transfers, bottom }: { transfers: FileTransfer[]; bottom: number }) {
  const colors = useColors()
  const shown = transfers.filter((x, i) => running(x) || (i === 0 && x.status === 'failed')).slice(0, SHOWN)
  if (shown.length === 0) return null
  return (
    <View
      style={[styles.panel, { backgroundColor: colors.card, borderTopColor: colors.separator, paddingBottom: bottom }]}
    >
      {shown.map((x) => (
        <Transfer key={x.id} transfer={x} />
      ))}
    </View>
  )
}

function Transfer({ transfer }: { transfer: FileTransfer }) {
  const colors = useColors()
  const { id, name, size, transferred, status } = transfer
  const failed = status === 'failed'
  const note = failed
    ? t('files.failed')
    : status === 'waiting'
      ? t('files.waiting')
      : t('files.of', { done: bytes(transferred, locale), total: bytes(size, locale) })
  return (
    <View style={styles.transfer}>
      <View style={styles.text}>
        <Text kind="callout" numberOfLines={1} ellipsizeMode="middle">
          {name}
        </Text>
        <View style={[styles.track, { backgroundColor: colors.fill }]}>
          <View
            style={[
              styles.progress,
              {
                width: `${size ? (transferred / size) * 100 : 0}%`,
                backgroundColor: failed ? colors.destructive : colors.primary,
              },
            ]}
          />
        </View>
        <Text kind="caption" color={failed ? 'destructive' : 'muted'} tabular>
          {note}
        </Text>
      </View>
      {!failed && (
        <IconButton
          icon="close"
          filled
          label={t('files.cancelTransfer')}
          onPress={() => command({ t: 'cancel-file', id })}
          testID="cancel-transfer"
        />
      )}
    </View>
  )
}

const styles = StyleSheet.create({
  panel: { borderTopWidth: StyleSheet.hairlineWidth, paddingHorizontal: 20, paddingTop: 12, gap: 14 },
  transfer: { flexDirection: 'row', alignItems: 'center', gap: 14 },
  text: { flex: 1, gap: 5 },
  track: { height: 4, borderRadius: 2, overflow: 'hidden' },
  progress: { height: 4, borderRadius: 2 },
})
