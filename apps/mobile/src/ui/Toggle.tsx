import { Switch, type SwitchProps } from 'react-native'

export function Toggle({ label, ...rest }: SwitchProps & { label: string }) {
  return <Switch accessibilityLabel={label} {...rest} style={{ alignSelf: 'center' }} />
}
