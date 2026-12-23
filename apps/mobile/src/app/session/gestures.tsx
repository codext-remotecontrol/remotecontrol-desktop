import { useState } from 'react'
import { ScrollView, StyleSheet, View } from 'react-native'

import type { PointerMode } from '@/engine'
import { t } from '@/i18n'
import { gestures } from '@/session/gestures'
import { useSession } from '@/session/store'
import { Group, Row } from '@/ui/Group'
import { Segmented } from '@/ui/Segmented'
import { SheetHeader } from '@/ui/SheetHeader'
import { GUTTER, SHEET_WIDTH } from '@/ui/theme'
import { useSheetPadding } from '@/ui/useSheetPadding'

export default function Gestures() {
  const paddingBottom = useSheetPadding()
  const [mode, setMode] = useState<PointerMode>(() => useSession.getState().pointerMode)
  return (
    <ScrollView alwaysBounceVertical={false} contentContainerStyle={{ paddingBottom }}>
      <SheetHeader title={t('gestures.title')} />
      <View style={styles.body}>
        <Segmented
          label={t('gestures.title')}
          value={mode}
          options={[
            { value: 'trackpad', label: t('bar.trackpad') },
            { value: 'touch', label: t('bar.touch') },
          ]}
          onChange={setMode}
        />
        <Group>
          {gestures[mode].map(({ does, how }) => (
            <Row key={does} label={t(does)} detail={t(how)} />
          ))}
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
})
