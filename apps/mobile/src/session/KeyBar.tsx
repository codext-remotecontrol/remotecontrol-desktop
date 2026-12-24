import { useEffect, useRef, useState } from 'react'
import { Pressable, ScrollView, StyleSheet, useWindowDimensions, View } from 'react-native'

import { RemoteEngine } from '@/engine'
import { t } from '@/i18n'
import { tick } from '@/lib/haptics'
import { type KeyBarLayout, type KeyCap, keyBar, pressModifier, type Sticky, usedModifiers } from '@/lib/keys'
import { useSettings } from '@/state/settings'
import { Icon } from '@/ui/Icon'
import { Text } from '@/ui/Text'

import { sendClipboard } from './controller'
import { useSession, useSessionComputer } from './store'

const KEY = 42
const GAP = 6
const PADDING = 7
/** Keys beside each other on a phone in portrait. */
const COLUMNS = 8
const WIDE_KEY = 50
/** With less left for the shortcuts, all keys scroll in one row. */
const PAGE_ROOM = 100
/** The bar reaches under the round corners of the keyboard. */
const UNDER = 40
const DOUBLE_TAP_MS = 320
const REPEAT_AFTER_MS = 380
const REPEAT_EVERY_MS = 55

export const keyBarHeight = (rows: 1 | 2) => rows * KEY + (rows - 1) * GAP + 2 * PADDING

type Props = {
  rows: 1 | 2
  sticky: Sticky
  onSticky: (next: Sticky) => void
  onHide: () => void
  inset: number
}

/** The keys a phone keyboard lacks. */
export function KeyBar({ rows, sticky, onSticky, onHide, inset }: Props) {
  const hostOs = useSession((s) => s.host?.os)
  const savedOs = useSessionComputer()?.os
  const layout = useSettings((s) => s.keyboardLayout)
  const { width } = useWindowDimensions()
  const [more, setMore] = useState(false)
  const lastTap = useRef({ bit: 0, at: 0 })
  const keys: KeyBarLayout = keyBar(hostOs ?? savedOs ?? null, layout)

  const padding = Math.max(inset, PADDING)
  const keyWidth = rows === 1 ? WIDE_KEY : (width - 2 * padding - (COLUMNS - 1) * GAP) / COLUMNS

  const press = (key: KeyCap) => {
    const { handle } = useSession.getState()
    if (!handle) return
    if (key.action.type === 'paste') {
      void sendClipboard(true)
      return
    }
    if (key.action.type === 'modifier') {
      const { bit } = key.action
      const doubleTap = lastTap.current.bit === bit && Date.now() - lastTap.current.at < DOUBLE_TAP_MS
      lastTap.current = { bit, at: Date.now() }
      tick()
      onSticky(pressModifier(sticky, bit, doubleTap))
      return
    }
    RemoteEngine.tapKey(handle, key.action.modifiers | sticky.armed | sticky.locked, key.action.code)
    onSticky(usedModifiers(sticky))
  }

  const cap = (key: KeyCap, fixedWidth?: number) => (
    <Cap key={key.id} cap={key} sticky={sticky} width={fixedWidth} onPress={() => press(key)} />
  )
  const fixed = (keys.system.length + keys.arrows.length + 2) * (WIDE_KEY + GAP)
  const tight = rows === 1 && width - 2 * padding - fixed < PAGE_ROOM
  const system = keys.system.map((k) => cap(k, tight ? undefined : keyWidth))
  const paging = (
    <>
      <Tool icon="moreKeys" width={keyWidth} label={t('key.more')} active={more} onPress={() => setMore((on) => !on)} />
      <Tool icon="hideKeyboard" width={keyWidth} label={t('key.hideKeyboard')} onPress={onHide} />
    </>
  )
  const arrows = keys.arrows.map((k) => cap(k, tight ? undefined : keyWidth))
  const page = (
    <View style={styles.page}>
      <ScrollView
        key={String(more)}
        horizontal
        showsHorizontalScrollIndicator={false}
        keyboardShouldPersistTaps="always"
        contentContainerStyle={styles.keys}
      >
        {tight && system}
        {tight && !more && arrows}
        {(more ? keys.navigation : keys.shortcuts).map((k) => cap(k))}
        {tight && more && arrows}
      </ScrollView>
    </View>
  )

  return (
    <View style={[styles.bar, { height: keyBarHeight(rows) + UNDER, paddingHorizontal: padding }]}>
      {rows === 1 ? (
        <View style={styles.row}>
          {!tight && (
            <>
              {system}
              <View style={styles.gap} />
              {arrows}
              <View style={styles.gap} />
            </>
          )}
          {page}
          {paging}
        </View>
      ) : (
        <>
          <View style={styles.row}>
            {system}
            {paging}
          </View>
          <View style={styles.row}>
            {arrows}
            {page}
          </View>
        </>
      )}
    </View>
  )
}

/** Keys without a width are in the part that scrolls. */
type CapProps = { cap: KeyCap; sticky: Sticky; width?: number; onPress: () => void }

function Cap({ cap, sticky, width, onPress }: CapProps) {
  const bit = cap.action.type === 'modifier' ? cap.action.bit : 0
  const locked = (sticky.locked & bit) !== 0
  const active = locked || (sticky.armed & bit) !== 0
  const latest = useRef(onPress)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)

  useEffect(() => {
    latest.current = onPress
  })
  useEffect(() => () => clearTimeout(timer.current), [])

  const repeat = () => {
    latest.current()
    timer.current = setTimeout(repeat, REPEAT_EVERY_MS)
  }
  const stop = () => clearTimeout(timer.current)
  // Keys that scroll away under the finger wait for the lift, so that scrolling never types.
  const immediate = width !== undefined && cap.repeats

  const color = active ? '#111113' : '#ffffff'
  const label = cap.label === 'key.function' ? (cap.text ?? '') : t(cap.label)
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={locked ? `${label}, ${t('key.locked')}` : label}
      accessibilityState={bit ? { selected: active } : undefined}
      testID={`key-${cap.id}`}
      delayLongPress={REPEAT_AFTER_MS}
      onPressIn={immediate ? onPress : undefined}
      onPress={immediate ? undefined : onPress}
      onLongPress={cap.repeats ? repeat : undefined}
      onPressOut={stop}
      style={({ pressed }) => [
        styles.key,
        width === undefined ? styles.loose : { width },
        active && styles.active,
        pressed && !active && styles.pressed,
      ]}
    >
      {cap.icon ? (
        <Icon name={cap.icon} size={18} color={color} />
      ) : (
        <Text
          maxFontSizeMultiplier={1.1}
          numberOfLines={1}
          adjustsFontSizeToFit={width !== undefined}
          style={[(cap.text?.length ?? 0) > 1 ? styles.word : styles.sign, { color }]}
        >
          {cap.text}
        </Text>
      )}
      {locked && <View style={styles.lock} />}
    </Pressable>
  )
}

type ToolProps = {
  icon: 'moreKeys' | 'hideKeyboard'
  label: string
  width: number
  active?: boolean
  onPress: () => void
}

function Tool({ icon, label, width, active = false, onPress }: ToolProps) {
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ selected: active }}
      testID={icon}
      onPress={onPress}
      style={({ pressed }) => [styles.tool, { width }, active && styles.pressed, pressed && styles.dim]}
    >
      <Icon name={icon} size={20} color="rgba(255,255,255,0.8)" />
    </Pressable>
  )
}

const styles = StyleSheet.create({
  bar: { backgroundColor: '#1c1c1f', paddingTop: PADDING, gap: GAP, marginBottom: -UNDER },
  row: { flexDirection: 'row', gap: GAP, height: KEY },
  gap: { width: 4 },
  page: { flex: 1 },
  keys: { gap: GAP },
  key: {
    height: KEY,
    borderRadius: 10,
    borderCurve: 'continuous',
    alignItems: 'center',
    justifyContent: 'center',
    backgroundColor: 'rgba(255,255,255,0.13)',
  },
  loose: { minWidth: 48, paddingHorizontal: 12 },
  active: { backgroundColor: '#ffffff' },
  pressed: { backgroundColor: 'rgba(255,255,255,0.28)' },
  tool: { borderRadius: 10, alignItems: 'center', justifyContent: 'center' },
  dim: { opacity: 0.5 },
  sign: { fontSize: 20, lineHeight: 26 },
  word: { fontSize: 15, lineHeight: 20, fontWeight: '500' },
  lock: { position: 'absolute', bottom: 5, width: 14, height: 2, borderRadius: 1, backgroundColor: '#111113' },
})
