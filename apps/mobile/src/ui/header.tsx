import type { NativeStackNavigationOptions } from 'expo-router'
import { Platform, View } from 'react-native'

import { IconButton } from './IconButton'
import { type IconName, icons } from './icons'

type HeaderButton = { icon: IconName; label: string; onPress: () => void }

/** Buttons on the right of the navigation bar: real bar buttons on iOS, icon buttons on Android. */
export function headerButtons(buttons: HeaderButton[]): NativeStackNavigationOptions {
  if (Platform.OS === 'ios') {
    return {
      unstable_headerRightItems: () =>
        buttons.map(({ icon, label, onPress }) => ({
          type: 'button',
          label,
          accessibilityLabel: label,
          icon: { type: 'sfSymbol', name: icons[icon].ios },
          onPress,
        })),
    }
  }
  return {
    headerRight: () => (
      <View style={{ flexDirection: 'row' }}>
        {buttons.map((b) => (
          <IconButton key={b.icon} {...b} />
        ))}
      </View>
    ),
  }
}
