import { Host, Switch } from '@expo/ui/jetpack-compose'
import { semantics } from '@expo/ui/jetpack-compose/modifiers'
import type { SwitchProps } from 'react-native'

import { useColors } from './theme'

type Props = Pick<SwitchProps, 'value' | 'disabled' | 'onValueChange'> & { label: string }

/** Material 3, like the sliders and segments; React Native's own switch still has the old design. */
export function Toggle({ label, value = false, disabled, onValueChange }: Props) {
  const colors = useColors()
  return (
    <Host matchContents style={{ alignSelf: 'center' }}>
      <Switch
        value={value}
        enabled={!disabled}
        onCheckedChange={(on) => void onValueChange?.(on)}
        colors={{
          checkedThumbColor: '#ffffff',
          checkedTrackColor: colors.primary,
          uncheckedThumbColor: colors.muted,
          uncheckedTrackColor: colors.fill,
          uncheckedBorderColor: colors.faint,
        }}
        modifiers={[semantics({ contentDescription: label })]}
      />
    </Host>
  )
}
