import { Appearance as System } from 'react-native'

import { type Appearance, changeSettings } from './settings'

export function applyAppearance(appearance: Appearance): void {
  System.setColorScheme(appearance === 'system' ? 'unspecified' : appearance)
}

export function changeAppearance(appearance: Appearance): void {
  changeSettings({ appearance })
  applyAppearance(appearance)
}
