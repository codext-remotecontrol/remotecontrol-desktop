import { createContext, use } from 'react'
import { useColorScheme } from 'react-native'

const light = {
  background: '#f3f3f5',
  card: '#ffffff',
  text: '#1d1d1f',
  muted: '#6e6e73',
  faint: '#a1a1a6',
  primary: '#0a6cf0',
  destructive: '#d92d23',
  success: '#28b14c',
  separator: 'rgba(0,0,0,0.09)',
  fill: 'rgba(0,0,0,0.055)',
  press: 'rgba(0,0,0,0.07)',
  selected: '#d6e5fd',
}

export type Colors = typeof light

const dark: Colors = {
  background: '#1b1b1d',
  card: '#262628',
  text: '#f2f2f4',
  muted: '#9a9aa1',
  faint: '#6c6c72',
  primary: '#2b8cff',
  destructive: '#ff5147',
  success: '#32d15d',
  separator: 'rgba(255,255,255,0.09)',
  fill: 'rgba(255,255,255,0.08)',
  press: 'rgba(255,255,255,0.1)',
  selected: '#204873',
}

/** The session is dark in both appearances, like a video. */
export const night: Colors = {
  ...dark,
  background: '#000000',
  card: '#1e1e21',
  text: '#ffffff',
  muted: 'rgba(255,255,255,0.7)',
  destructive: '#ff7b72',
  fill: 'rgba(255,255,255,0.14)',
  press: 'rgba(255,255,255,0.16)',
}

export const ColorOverride = createContext<Colors | null>(null)

export function useColors(): Colors {
  const scheme = useColorScheme()
  return use(ColorOverride) ?? (scheme === 'dark' ? dark : light)
}

export const systemColors = { light, dark }
export const GUTTER = 16
/** Sheets fill the width of a phone in landscape; their content does not have to. */
export const SHEET_WIDTH = 600
