import { GlassView, isLiquidGlassAvailable } from 'expo-glass-effect'
import { StyleSheet, View, type ViewProps } from 'react-native'

const glass = isLiquidGlassAvailable()

/** The surface of controls that float over the picture. */
export function Glass({ style, ...rest }: ViewProps) {
  if (glass) return <GlassView glassEffectStyle="regular" colorScheme="dark" isInteractive style={style} {...rest} />
  return <View style={[styles.solid, style]} {...rest} />
}

const styles = StyleSheet.create({
  solid: {
    backgroundColor: 'rgba(36,36,39,0.94)',
    borderWidth: StyleSheet.hairlineWidth,
    borderColor: 'rgba(255,255,255,0.14)',
  },
})
