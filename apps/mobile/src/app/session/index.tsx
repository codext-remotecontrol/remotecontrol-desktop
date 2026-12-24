import { useKeepAwake } from 'expo-keep-awake'
import { Link, useIsFocused, useNavigation, useRouter } from 'expo-router'
import { StatusBar } from 'expo-status-bar'
import { useEffect, useRef, useState } from 'react'
import { BackHandler, Platform, StyleSheet, useWindowDimensions, View } from 'react-native'
import { KeyboardStickyView } from 'react-native-keyboard-controller'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

import { RemoteScreen, type RemoteScreenRef } from '@/engine'
import { t } from '@/i18n'
import { editAction, NO_MODIFIERS, usedModifiers } from '@/lib/keys'
import { Controls, CONTROLS_LENGTH, CONTROLS_SIZE } from '@/session/Controls'
import { endWithScreen, keepLastPicture, pressKey } from '@/session/controller'
import { FirstGestures } from '@/session/FirstGestures'
import { KeyBar, keyBarHeight } from '@/session/KeyBar'
import { LastPicture } from '@/session/LastPicture'
import { fitPicture } from '@/session/layout'
import { overlayFor } from '@/session/covering'
import { Overlay, StatusPill } from '@/session/Overlay'
import { useSession, useSessionComputer, useSessionName } from '@/session/store'
import { useCameraSide } from '@/session/useCameraSide'
import { useDetachedKeyboard, useKeyboardHeight } from '@/session/useKeyboardHeight'
import { useLock } from '@/state/lock'
import { changeSettings, isTablet, useSettings } from '@/state/settings'
import { ColorOverride, night } from '@/ui/theme'

const LEAVE_WITHIN_MS = 250
const EDGE = 12
const opposite = { left: 'right', right: 'left' } as const

export default function SessionScreen() {
  const deviceId = useSession((s) => s.deviceId)
  return deviceId ? <LiveSession /> : <NoSession />
}

/** Reached without a computer, for example through an old link. */
function NoSession() {
  const router = useRouter()
  useEffect(() => router.dismissTo('/'), [router])
  return null
}

function LiveSession() {
  useKeepAwake()
  const router = useRouter()
  const navigation = useNavigation()
  const view = useWindowDimensions()
  const insets = useSafeAreaInsets()
  const cameraSide = useCameraSide()
  const settings = useSettings()
  const session = useSession()
  const { zoomed } = session
  const name = useSessionName()
  const saved = useSessionComputer()
  const locked = useLock((s) => s.locked)
  const focused = useIsFocused()
  // On Android a text field in a sheet keeps the focus after it closed, unless the picture takes it back.
  const covered = !focused && Platform.OS === 'android'

  const screen = useRef<RemoteScreenRef>(null)
  const leaving = useRef(false)
  const [keyboard, setKeyboard] = useState(false)
  const [sticky, setSticky] = useState(NO_MODIFIERS)
  const [controls, setControls] = useState(true)

  const orientation = view.width > view.height ? 'landscape' : 'portrait'
  const landscapePhone = orientation === 'landscape' && !isTablet
  const rows = view.width > 700 || orientation === 'landscape' ? 1 : 2
  const keyboardHeight = useKeyboardHeight()
  const detached = useDetachedKeyboard(keyboard, keyboardHeight)
  const typing = keyboard && (keyboardHeight > 0 || detached)
  // A small window of an iPad can end above the keyboard.
  const [keyboardOutside, setKeyboardOutside] = useState(0)
  const keyboardInside = Math.max(0, keyboardHeight - keyboardOutside)
  const keyboardBelow = keyboardHeight > 0 && keyboardInside === 0

  const obscured = {
    top: insets.top,
    left: insets.left,
    right: insets.right,
    bottom: typing ? (keyboardInside || insets.bottom) + keyBarHeight(rows) : 0,
  }
  const rect = fitPicture(view, obscured, session.aspect ?? saved?.aspect ?? 1.6)
  const overlay = overlayFor(session)
  const working = overlay.kind === 'none' || overlay.kind === 'pill'

  // On a phone the controls go beside the picture, away from the camera; everywhere else to the bottom.
  const dock = settings.docks[orientation] ?? (landscapePhone ? (cameraSide === 'right' ? 'left' : 'right') : 'bottom')
  const beside = dock === 'left' ? rect.x : view.width - rect.x - rect.width
  const offset =
    dock === 'bottom'
      ? Math.max(insets.bottom, EDGE)
      : Math.max(landscapePhone && cameraSide !== opposite[dock] ? insets[dock] : EDGE, (beside - CONTROLS_SIZE) / 2)
  const below = view.height - rect.y - rect.height
  const fitsBelow = orientation === 'portrait' && below > CONTROLS_LENGTH + 2 * EDGE
  const besidePicture = (dock === 'bottom' ? below : beside) >= offset + CONTROLS_SIZE
  const coversPicture = zoomed || !(fitsBelow || besidePicture)

  // Keys that are held down go with the bar that shows them.
  const hideKeyboard = () => {
    setKeyboard(false)
    setSticky(NO_MODIFIERS)
  }

  const leave = async () => {
    if (leaving.current) return
    leaving.current = true
    hideKeyboard()
    await Promise.race([keepLastPicture(), new Promise((resolve) => setTimeout(resolve, LEAVE_WITHIN_MS))])
    if (router.canGoBack()) router.back()
    else router.replace('/')
  }

  useEffect(endWithScreen, [])

  useEffect(() => {
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      // A sheet is open and closes itself.
      if (!navigation.isFocused()) return false
      if (keyboard) hideKeyboard()
      else void leave()
      return true
    })
    return () => subscription.remove()
  })

  const { zoomResets } = session
  useEffect(() => {
    if (zoomResets > 0) void screen.current?.resetZoom()
  }, [zoomResets])

  return (
    <ColorOverride value={night}>
      <StatusBar hidden animated />
      <View style={styles.page}>
        {session.handle && (
          <RemoteScreen
            key={session.handle}
            ref={screen}
            session={session.handle}
            style={StyleSheet.absoluteFill}
            pointerMode={session.pointerMode}
            keyboard={keyboard}
            inputEnabled={!locked && !covered}
            modifiers={sticky.armed | sticky.locked}
            naturalScrolling={settings.naturalScrolling}
            pointerSpeed={settings.pointerSpeed}
            scrollSpeed={settings.scrollSpeed}
            haptics={settings.haptics}
            obscured={obscured}
            onFirstFrame={() => useSession.setState({ hasPicture: true, seen: true })}
            onModifiersUsed={() => setSticky(usedModifiers)}
            onKeyboardClosed={hideKeyboard}
            onEditAction={({ nativeEvent }) => {
              const os = session.host?.os ?? saved?.os ?? null
              const action = editAction(nativeEvent.action, os, settings.keyboardLayout)
              if (!action) return
              pressKey(action, sticky.armed | sticky.locked)
              if (action.type === 'tap') setSticky(usedModifiers)
            }}
            onKeyboardOutside={({ nativeEvent }) => setKeyboardOutside(nativeEvent.height)}
            onZoomChange={({ nativeEvent }) => {
              const next = nativeEvent.scale > 1.01
              if (zoomed && !next) setControls(true)
              if (next !== zoomed) useSession.setState({ zoomed: next })
            }}
            onToggleControls={() => setControls((on) => !on)}
            onInteraction={({ nativeEvent }) => nativeEvent.active && coversPicture && setControls(false)}
            accessible
            accessibilityLabel={t('session.screen', { name })}
          />
        )}
        {!session.hasPicture && <LastPicture rect={rect} />}
        <Link.AppleZoomTarget>
          <View
            pointerEvents="none"
            style={{ position: 'absolute', left: rect.x, top: rect.y, width: rect.width, height: rect.height }}
          />
        </Link.AppleZoomTarget>
        {overlay.kind === 'pill' && (
          <StatusPill
            reason={overlay.reason}
            top={orientation === 'portrait' ? rect.y + rect.height + 16 : Math.max(insets.top, EDGE)}
          />
        )}
        {working && !keyboard && (
          <Controls
            view={view}
            dock={dock}
            offset={offset}
            top={fitsBelow ? rect.y + rect.height : 0}
            shown={controls}
            onShow={() => setControls(true)}
            onDock={(next) => changeSettings({ docks: { ...settings.docks, [orientation]: next } })}
            onKeyboard={() => setKeyboard(true)}
            onLeave={() => void leave()}
          />
        )}
        {overlay.kind === 'none' && !keyboard && (
          <FirstGestures
            area={{
              top: orientation === 'portrait' ? rect.y + rect.height : 0,
              bottom: orientation === 'portrait' ? 90 : 0,
            }}
          />
        )}
        {working && (
          <KeyboardStickyView
            // Beside a sheet on the iPad it would come up with the keyboard of the chat.
            style={[styles.keys, !focused && styles.hidden]}
            offset={{
              closed: detached ? -insets.bottom : keyBarHeight(rows),
              opened: keyboardOutside - (keyboardBelow ? insets.bottom : 0),
            }}
            pointerEvents={typing ? 'auto' : 'none'}
            accessibilityElementsHidden={!typing}
            importantForAccessibility={typing ? 'auto' : 'no-hide-descendants'}
          >
            <KeyBar
              rows={rows}
              sticky={sticky}
              onSticky={setSticky}
              onHide={hideKeyboard}
              inset={Math.max(insets.left, insets.right)}
            />
          </KeyboardStickyView>
        )}
        <Overlay overlay={overlay} onLeave={() => void leave()} />
      </View>
    </ColorOverride>
  )
}

const styles = StyleSheet.create({
  page: { flex: 1, backgroundColor: '#000000', overflow: 'hidden' },
  keys: { position: 'absolute', left: 0, right: 0, bottom: 0 },
  hidden: { opacity: 0 },
})
