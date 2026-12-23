import { SymbolView, type SymbolWeight } from 'expo-symbols'
import type { ColorValue } from 'react-native'

import { type IconName, icons } from './icons'
import { useColors } from './theme'

type Props = { name: IconName; size?: number; color?: ColorValue; weight?: SymbolWeight }

export function Icon({ name, size = 22, color, weight = 'medium' }: Props) {
  const colors = useColors()
  return (
    <SymbolView
      name={icons[name]}
      size={size}
      weight={weight}
      tintColor={color ?? colors.text}
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
    />
  )
}
