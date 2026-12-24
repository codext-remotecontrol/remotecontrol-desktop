import { HostDefaults } from '@expo/ui/jetpack-compose'
import type { ReactNode } from 'react'
import { useColorScheme } from 'react-native'

import { systemColors } from './theme'

type Hex = `#${string}`

const theme = (primary: Hex, chosen: Hex, text: Hex) => ({
  seedColor: primary,
  colorOverrides: {
    primary,
    secondaryContainer: chosen,
    onSecondaryContainer: text,
    tertiaryContainer: chosen,
    onTertiaryContainer: text,
  },
})

const themes = {
  light: theme(systemColors.light.primary as Hex, '#d9e6fd', systemColors.light.text as Hex),
  dark: theme(systemColors.dark.primary as Hex, '#23406b', systemColors.dark.text as Hex),
}

/** Material marks the chosen entry of a menu in the third colour of its palette, a pink next to the blue of the app. */
export function NativeTheme({ children }: { children: ReactNode }) {
  return <HostDefaults value={themes[useColorScheme() === 'dark' ? 'dark' : 'light']}>{children}</HostDefaults>
}
