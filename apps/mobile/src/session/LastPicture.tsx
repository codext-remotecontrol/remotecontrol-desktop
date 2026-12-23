import { Image } from 'expo-image'
import { StyleSheet, View } from 'react-native'
import Animated, { FadeIn, FadeOut } from 'react-native-reanimated'

import { pictureUri } from '@/state/pictures'

import type { Rect } from './layout'
import { useSessionComputer } from './store'

/** Stands where the live picture will be, so that it only comes to life when the connection is there. */
export function LastPicture({ rect }: { rect: Rect }) {
  const picture = useSessionComputer()?.picture
  if (!picture) return null
  return (
    <Animated.View exiting={FadeOut.duration(180)} pointerEvents="none" style={StyleSheet.absoluteFill}>
      <Image
        source={pictureUri(picture)}
        contentFit="cover"
        style={{ position: 'absolute', left: rect.x, top: rect.y, width: rect.width, height: rect.height }}
        accessible={false}
      />
    </Animated.View>
  )
}

const BACKDROP_DELAY = 350

/** The last picture out of focus, behind a message. A fast connection is there before it shows. */
export function Backdrop({ delayed }: { delayed: boolean }) {
  const picture = useSessionComputer()?.picture
  return (
    <Animated.View
      entering={FadeIn.duration(250).delay(delayed ? BACKDROP_DELAY : 0)}
      exiting={FadeOut.duration(180)}
      style={[StyleSheet.absoluteFill, styles.backdrop]}
    >
      {picture && (
        <Image
          source={pictureUri(picture)}
          contentFit="cover"
          blurRadius={40}
          style={StyleSheet.absoluteFill}
          accessible={false}
        />
      )}
      <View style={[StyleSheet.absoluteFill, styles.shade]} />
    </Animated.View>
  )
}

const styles = StyleSheet.create({
  backdrop: { backgroundColor: '#000000' },
  shade: { backgroundColor: 'rgba(12,12,14,0.62)' },
})
