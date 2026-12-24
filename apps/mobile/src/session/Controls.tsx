import { MenuView } from '@expo/ui/community/menu'
import { useRouter } from 'expo-router'
import { Pressable, StyleSheet, View } from 'react-native'
import { Gesture, GestureDetector } from 'react-native-gesture-handler'
import Animated, {
  FadeIn,
  FadeOut,
  LinearTransition,
  useAnimatedStyle,
  useSharedValue,
  withSpring,
} from 'react-native-reanimated'
import { scheduleOnRN } from 'react-native-worklets'

import { t } from '@/i18n'
import { tick } from '@/lib/haptics'
import { toast } from '@/state/toast'
import { Glass } from '@/ui/Glass'
import { Icon } from '@/ui/Icon'
import { IconButton } from '@/ui/IconButton'

import { command } from './controller'
import { type Dock, nearestDock, type Size } from './layout'
import { useSession } from './store'

export const CONTROLS_SIZE = 56
const BUTTON = 48
export const CONTROLS_LENGTH = 5 * BUTTON + CONTROLS_SIZE - BUTTON

type Props = {
  view: Size
  dock: Dock
  /** Distance from the edge the controls are docked to. */
  offset: number
  /** Where the room for them starts. */
  top: number
  shown: boolean
  onShow: () => void
  onDock: (dock: Dock) => void
  onKeyboard: () => void
  onLeave: () => void
}

/** The floating controls. While the person works only a small handle stays. */
export function Controls({ view, dock, offset, top, shown, onShow, onDock, onKeyboard, onLeave }: Props) {
  const x = useSharedValue(0)
  const y = useSharedValue(0)
  const recording = useSession((s) => !!s.recording)

  const drop = (absoluteX: number, absoluteY: number) => {
    const next = nearestDock({ x: absoluteX, y: absoluteY }, view)
    if (next === dock) return
    tick()
    onDock(next)
  }
  const drag = Gesture.Pan()
    .minDistance(12)
    .onUpdate((e) => {
      x.value = e.translationX
      y.value = e.translationY
    })
    .onEnd((e) => {
      scheduleOnRN(drop, e.absoluteX, e.absoluteY)
      x.value = withSpring(0, { duration: 350, dampingRatio: 0.9 })
      y.value = withSpring(0, { duration: 350, dampingRatio: 0.9 })
    })
  const dragged = useAnimatedStyle(() => ({ transform: [{ translateX: x.value }, { translateY: y.value }] }))

  const vertical = dock !== 'bottom'
  return (
    <View
      pointerEvents="box-none"
      style={[StyleSheet.absoluteFill, places[dock], { paddingTop: top, [`padding${edge[dock]}`]: offset }]}
    >
      <GestureDetector gesture={drag}>
        <Animated.View layout={LinearTransition.springify().duration(350).dampingRatio(0.9)} style={dragged}>
          {shown ? (
            <Animated.View key="bar" entering={FadeIn.duration(160)} exiting={FadeOut.duration(160)}>
              <Glass
                style={[styles.bar, vertical && styles.vertical]}
                accessibilityRole="toolbar"
                accessibilityLabel={t('session.label')}
              >
                <Buttons onKeyboard={onKeyboard} onLeave={onLeave} />
              </Glass>
            </Animated.View>
          ) : (
            <Animated.View key="handle" entering={FadeIn.duration(160)} exiting={FadeOut.duration(160)}>
              <Pressable
                accessibilityRole="button"
                accessibilityLabel={t('session.showControls')}
                onPress={onShow}
                testID="show-controls"
                style={[styles.target, vertical && styles.targetVertical]}
              >
                <View style={[styles.handle, vertical && styles.handleVertical, recording && styles.recording]} />
              </Pressable>
            </Animated.View>
          )}
        </Animated.View>
      </GestureDetector>
    </View>
  )
}

function Buttons({ onKeyboard, onLeave }: { onKeyboard: () => void; onLeave: () => void }) {
  const router = useRouter()
  const mode = useSession((s) => s.pointerMode)
  const connected = useSession((s) => s.status === 'connected')
  const canControl = useSession((s) => s.permissions?.control !== false)
  const news = useSession((s) => !!s.recording || s.unread > 0)
  const trackpad = mode === 'trackpad'

  const switchMode = () => {
    tick()
    useSession.setState({ pointerMode: trackpad ? 'touch' : 'trackpad' })
    toast(t(trackpad ? 'bar.touchHint' : 'bar.trackpadHint'))
  }
  return (
    <>
      <IconButton
        icon="keyboard"
        label={t('bar.keyboard')}
        disabled={!connected || !canControl}
        onPress={onKeyboard}
        style={styles.button}
        testID="keyboard"
      />
      <IconButton
        icon={trackpad ? 'trackpad' : 'touch'}
        label={t(trackpad ? 'bar.switchToTouch' : 'bar.switchToTrackpad')}
        disabled={!canControl}
        onPress={switchMode}
        style={styles.button}
        testID="mode"
      />
      <Displays />
      <View>
        <IconButton
          icon="more"
          label={t('bar.more')}
          onPress={() => router.push('/session/more')}
          style={styles.button}
          testID="more"
        />
        {news && <View style={styles.news} pointerEvents="none" />}
      </View>
      <IconButton
        icon="close"
        size={20}
        label={t('bar.disconnect')}
        onPress={onLeave}
        style={styles.button}
        testID="leave"
      />
    </>
  )
}

function Displays() {
  const displays = useSession((s) => s.host?.displays) ?? []
  const current = useSession((s) => s.display)
  if (displays.length < 2) return null
  return (
    <MenuView
      actions={displays.map((d) => ({ id: String(d.id), title: d.name, state: d.id === current ? 'on' : 'off' }))}
      onPressAction={({ nativeEvent }) => command({ t: 'select-display', id: Number(nativeEvent.event) })}
    >
      <View
        style={styles.button}
        accessible
        accessibilityRole="button"
        accessibilityLabel={t('bar.displays')}
        testID="displays"
      >
        <Icon name="displays" size={22} />
      </View>
    </MenuView>
  )
}

const edge = { bottom: 'Bottom', left: 'Left', right: 'Right' } as const

const places = StyleSheet.create({
  bottom: { justifyContent: 'flex-end', alignItems: 'center' },
  left: { justifyContent: 'center', alignItems: 'flex-start' },
  right: { justifyContent: 'center', alignItems: 'flex-end' },
})

const styles = StyleSheet.create({
  bar: {
    flexDirection: 'row',
    padding: (CONTROLS_SIZE - BUTTON) / 2,
    borderRadius: CONTROLS_SIZE / 2,
    borderCurve: 'continuous',
  },
  vertical: { flexDirection: 'column' },
  button: { width: BUTTON, height: BUTTON, alignItems: 'center', justifyContent: 'center' },
  news: { position: 'absolute', top: 11, right: 9, width: 8, height: 8, borderRadius: 4, backgroundColor: '#ff453a' },
  target: { width: 88, height: 44, alignItems: 'center', justifyContent: 'center' },
  targetVertical: { width: 44, height: 88 },
  handle: {
    width: 44,
    height: 6,
    borderRadius: 3,
    backgroundColor: 'rgba(255,255,255,0.55)',
    borderWidth: StyleSheet.hairlineWidth,
    borderColor: 'rgba(0,0,0,0.35)',
  },
  handleVertical: { width: 6, height: 44 },
  recording: { backgroundColor: '#ff453a' },
})
