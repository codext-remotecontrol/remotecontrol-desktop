import { Text as NativeText, type TextProps as NativeTextProps, type TextStyle } from 'react-native'

import { type Colors, useColors } from './theme'

const kinds = {
  hero: { fontSize: 28, lineHeight: 34, fontWeight: '700' },
  title: { fontSize: 20, lineHeight: 25, fontWeight: '600' },
  headline: { fontSize: 17, lineHeight: 22, fontWeight: '600' },
  body: { fontSize: 17, lineHeight: 22 },
  callout: { fontSize: 15, lineHeight: 20 },
  footnote: { fontSize: 13, lineHeight: 18 },
  caption: { fontSize: 12, lineHeight: 16 },
} satisfies Record<string, TextStyle>

export type TextKind = keyof typeof kinds

export type TextProps = NativeTextProps & {
  kind?: TextKind
  color?: keyof Colors
  center?: boolean
  /** Digits of the same width, for numbers that change. */
  tabular?: boolean
}

export function Text({ kind = 'body', color = 'text', center, tabular, style, ...rest }: TextProps) {
  const colors = useColors()
  return (
    <NativeText
      maxFontSizeMultiplier={kind === 'hero' ? 1.5 : 1.9}
      {...rest}
      style={[
        kinds[kind],
        { color: colors[color] },
        center && { textAlign: 'center' },
        tabular && { fontVariant: ['tabular-nums'] },
        style,
      ]}
    />
  )
}
