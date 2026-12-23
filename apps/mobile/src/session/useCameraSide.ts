import * as ScreenOrientation from 'expo-screen-orientation'
import { useEffect, useState } from 'react'

/** The side of a phone in landscape where its camera sits. */
export function useCameraSide(): 'left' | 'right' {
  const [side, setSide] = useState<'left' | 'right'>('left')
  useEffect(() => {
    const read = (orientation: ScreenOrientation.Orientation) => {
      if (orientation === ScreenOrientation.Orientation.LANDSCAPE_LEFT) setSide('right')
      if (orientation === ScreenOrientation.Orientation.LANDSCAPE_RIGHT) setSide('left')
    }
    void ScreenOrientation.getOrientationAsync().then(read)
    const subscription = ScreenOrientation.addOrientationChangeListener((e) => read(e.orientationInfo.orientation))
    return () => subscription.remove()
  }, [])
  return side
}
