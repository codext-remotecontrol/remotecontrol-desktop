import { Image } from 'expo-image'
import { useEffect, useImperativeHandle, useRef, useState } from 'react'
import {
  type GestureResponderEvent,
  type LayoutChangeEvent,
  StyleSheet,
  TextInput,
  type TextInputInstance,
  View,
} from 'react-native'
import Svg, { Path } from 'react-native-svg'

import type { RemoteScreenProps } from '../../modules/remote-engine/src/RemoteScreen'
import { fitPicture } from '../../src/session/layout'
import { mockPicture, RemoteEngine } from './engine'

const NONE = { top: 0, right: 0, bottom: 0, left: 0 }

type Touch = { x: number; y: number; at: number; count: number; moved: boolean; distance: number; scale: number }

const spread = (e: GestureResponderEvent) => {
  const [a, b] = e.nativeEvent.touches
  return a && b ? Math.hypot(a.pageX - b.pageX, a.pageY - b.pageY) : 0
}

/** Draws a picture of a desktop where the native view shows the video. */
export function RemoteScreen(props: RemoteScreenProps) {
  const { ref, session, pointerMode, keyboard, obscured = NONE, pointerSpeed, style, ...rest } = props
  const [view, setView] = useState({ width: 0, height: 0 })
  const [picture, setPicture] = useState(() => mockPicture(session))
  const [pointer, setPointer] = useState({ x: 0.52, y: 0.46 })
  const [scale, setScale] = useState(1)
  const touch = useRef<Touch | null>(null)
  const input = useRef<TextInputInstance>(null)
  const { onFirstFrame } = props

  useImperativeHandle(ref, () => ({ resetZoom: async () => setScale(1) }))

  useEffect(() => {
    const subscription = RemoteEngine.addListener('onSessionEvent', (e) => {
      if (e.session === session && e.event.type === 'video-config') setPicture(mockPicture(session))
    })
    return () => subscription.remove()
  }, [session])

  const visible = picture !== null
  useEffect(() => {
    if (visible) onFirstFrame?.()
  }, [visible, onFirstFrame])

  useEffect(() => {
    if (keyboard) input.current?.focus()
    else input.current?.blur()
  }, [keyboard])

  const start = (e: GestureResponderEvent) => {
    const { pageX, pageY, touches } = e.nativeEvent
    const count = Math.max(touches.length, touch.current?.count ?? 0)
    touch.current = { x: pageX, y: pageY, at: Date.now(), count, moved: false, distance: spread(e), scale }
  }
  const move = (e: GestureResponderEvent) => {
    const t = touch.current
    if (!t) return
    const { pageX, pageY, locationX, locationY, touches } = e.nativeEvent
    const dx = pageX - t.x
    const dy = pageY - t.y
    if (!t.moved && Math.hypot(dx, dy) < 4) return
    if (!t.moved) props.onInteraction?.({ nativeEvent: { active: true } })
    t.moved = true
    if (touches.length === 2 && t.distance) {
      const next = Math.min(8, Math.max(1, (t.scale * spread(e)) / t.distance))
      setScale(next)
      props.onZoomChange?.({ nativeEvent: { scale: next } })
      return
    }
    const clamp = (n: number) => Math.min(1, Math.max(0, n))
    if (pointerMode === 'touch') setPointer({ x: clamp(locationX / rect.width), y: clamp(locationY / rect.height) })
    else {
      setPointer((p) => ({
        x: clamp(p.x + (dx * 1.6 * pointerSpeed) / rect.width),
        y: clamp(p.y + (dy * 1.6 * pointerSpeed) / rect.height),
      }))
      t.x = pageX
      t.y = pageY
    }
  }
  const end = (e: GestureResponderEvent) => {
    const t = touch.current
    if (!t || e.nativeEvent.touches.length > 0) return
    if (t.moved) props.onInteraction?.({ nativeEvent: { active: false } })
    else if (t.count === 3) props.onToggleControls?.()
    else if (t.count === 1) props.onModifiersUsed?.()
    touch.current = null
  }

  const aspect = picture?.aspect ?? 1.6
  // A flat strip above the keyboard would make the picture tiny: keep its size and follow the pointer instead.
  const free = view.height - obscured.top - obscured.bottom
  const typing = obscured.bottom > 0 && free < view.width / aspect / 2
  const rect = fitPicture(view, typing ? { ...obscured, bottom: 0 } : obscured, aspect)
  const lift = typing ? Math.max(0, pointer.y * rect.height - free * 0.55) : 0

  return (
    <View
      {...rest}
      style={[style, styles.view]}
      onLayout={(e: LayoutChangeEvent) => setView(e.nativeEvent.layout)}
      onStartShouldSetResponder={() => true}
      onResponderGrant={start}
      onResponderStart={start}
      onResponderMove={move}
      onResponderEnd={end}
    >
      {picture && (
        <View
          pointerEvents="none"
          style={{
            position: 'absolute',
            left: rect.x,
            top: rect.y - lift,
            width: rect.width,
            height: rect.height,
            transform: [
              { translateX: (0.5 - pointer.x) * rect.width * (scale - 1) },
              { translateY: (0.5 - pointer.y) * rect.height * (scale - 1) },
              { scale },
            ],
          }}
        >
          <Image source={picture.source} style={StyleSheet.absoluteFill} contentFit="fill" />
          <Svg
            width={16}
            height={22}
            viewBox="0 0 16 22"
            style={{
              position: 'absolute',
              left: pointer.x * rect.width,
              top: pointer.y * rect.height,
              transform: [{ scale: 0.8 / scale }],
            }}
          >
            <Path d="M1 1v16l4-3.6 2.7 6.3 2.8-1.2-2.7-6.1H13z" fill="#000" stroke="#fff" strokeWidth={1.4} />
          </Svg>
        </View>
      )}
      <TextInput
        ref={input}
        style={styles.input}
        keyboardAppearance="dark"
        autoCorrect={false}
        autoCapitalize="none"
        onChangeText={() => props.onModifiersUsed?.()}
        onBlur={() => props.onKeyboardClosed?.()}
      />
    </View>
  )
}

const styles = StyleSheet.create({
  view: { overflow: 'hidden', backgroundColor: '#000' },
  input: { position: 'absolute', top: 0, left: 0, width: 1, height: 1, opacity: 0 },
})
