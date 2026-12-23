import * as ScreenOrientation from 'expo-screen-orientation'
import { useEffect, useState } from 'react'

const { Orientation } = ScreenOrientation

/** The side of a phone in landscape where its camera sits; null until the system tells after a start in landscape. */
export function useCameraSide(): 'left' | 'right' | null {
  const [side, setSide] = useState<'left' | 'right' | null>(null)
  useEffect(() => {
    const read = (orientation: ScreenOrientation.Orientation) => {
      if (orientation === Orientation.LANDSCAPE_LEFT) setSide('right')
      if (orientation === Orientation.LANDSCAPE_RIGHT) setSide('left')
    }
    void ScreenOrientation.getOrientationAsync().then(read)
    const subscription = ScreenOrientation.addOrientationChangeListener((e) => read(e.orientationInfo.orientation))
    return () => subscription.remove()
  }, [])
  return side
}
