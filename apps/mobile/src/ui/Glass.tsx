import { GlassView, isLiquidGlassAvailable } from 'expo-glass-effect'
import { StyleSheet, View, type ViewProps } from 'react-native'

const glass = isLiquidGlassAvailable()

/** The surface of controls that float over the picture. The tint keeps them readable if iOS skips the glass effect. */
export function Glass({ style, ...rest }: ViewProps) {
  if (glass) {
    return (
      <GlassView glassEffectStyle="regular" colorScheme="dark" isInteractive style={[styles.tint, style]} {...rest} />
    )
  }
  return <View style={[styles.solid, style]} {...rest} />
}

const styles = StyleSheet.create({
  tint: { backgroundColor: 'rgba(28,28,30,0.62)' },
  solid: {
    backgroundColor: 'rgba(36,36,39,0.94)',
    borderWidth: StyleSheet.hairlineWidth,
    borderColor: 'rgba(255,255,255,0.14)',
  },
})
