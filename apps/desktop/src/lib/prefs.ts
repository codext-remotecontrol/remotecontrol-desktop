import type { Language, Theme } from './types'

const THEME_KEY = 'rc.theme'
const LANG_KEY = 'rc.language'

export function storedTheme(): Theme {
  const v = safeGet(THEME_KEY)
  return v === 'light' || v === 'dark' ? v : 'system'
}

export function storedLanguage(): Language {
  const v = safeGet(LANG_KEY)
  return v === 'en' || v === 'de' ? v : 'system'
}

export function storePrefs(theme: Theme, language: Language) {
  safeSet(THEME_KEY, theme)
  safeSet(LANG_KEY, language)
}

function safeGet(key: string): string | null {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

function safeSet(key: string, value: string) {
  try {
    if (localStorage.getItem(key) !== value) localStorage.setItem(key, value)
  } catch {
    /* storage unavailable */
  }
}

let forcedDark = false
let currentTheme: Theme = 'system'
const media = typeof window !== 'undefined' ? window.matchMedia('(prefers-color-scheme: dark)') : null

function paint() {
  const dark = forcedDark || currentTheme === 'dark' || (currentTheme === 'system' && !!media?.matches)
  document.documentElement.classList.toggle('dark', dark)
  document.documentElement.style.colorScheme = dark ? 'dark' : 'light'
}

export function applyTheme(theme: Theme) {
  currentTheme = theme
  paint()
}

export function forceDark(on: boolean) {
  forcedDark = on
  paint()
}

media?.addEventListener('change', paint)

export function onPrefsChanged(cb: (theme: Theme, language: Language) => void): () => void {
  const handler = (e: StorageEvent) => {
    if (e.key === THEME_KEY || e.key === LANG_KEY) cb(storedTheme(), storedLanguage())
  }
  window.addEventListener('storage', handler)
  return () => window.removeEventListener('storage', handler)
}
