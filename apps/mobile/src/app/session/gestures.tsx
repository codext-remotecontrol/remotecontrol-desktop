import { useState } from 'react'
import { View } from 'react-native'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

import type { PointerMode } from '@/engine'
import { t } from '@/i18n'
import { gestures } from '@/session/gestures'
import { useSession } from '@/session/store'
import { Group, Row } from '@/ui/Group'
import { Segmented } from '@/ui/Segmented'
import { SheetHeader } from '@/ui/SheetHeader'

export default function Gestures() {
  const insets = useSafeAreaInsets()
  const [mode, setMode] = useState<PointerMode>(() => useSession.getState().pointerMode)
  return (
    <View style={{ paddingBottom: Math.max(insets.bottom, 20) }}>
      <SheetHeader title={t('gestures.title')} />
      <View style={{ paddingHorizontal: 16, paddingTop: 6, gap: 16 }}>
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
    </View>
  )
}
