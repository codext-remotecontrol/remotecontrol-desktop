import { Platform } from 'react-native'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

/** Room below the content of a sheet that is as high as its content. iOS adds the home indicator's inset itself. */
export function useSheetPadding(): number {
  const { bottom } = useSafeAreaInsets()
  return Platform.OS === 'ios' ? 12 : bottom + 20
}
