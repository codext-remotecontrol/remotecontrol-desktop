import { create } from 'zustand'
import { api, listen } from './api'
import { resolveLocale, translate, type Locale, type MessageKey } from './i18n'
import { applyTheme, onPrefsChanged, storedLanguage, storedTheme, storePrefs } from './prefs'
import type { AppState, Settings } from './types'

type AppStore = {
  state: AppState | null
  settings: Settings | null
  locale: Locale
  loadError: string | null
  setState: (s: AppState) => void
  setSettings: (s: Settings) => void
  patchSettings: (patch: Partial<Settings>) => Promise<Settings>
}

export const useApp = create<AppStore>((set, get) => ({
  state: null,
  settings: null,
  locale: resolveLocale(storedLanguage()),
  loadError: null,
  setState: (state) => set({ state }),
  setSettings: (settings) => {
    storePrefs(settings.theme, settings.language)
    applyTheme(settings.theme)
    set({ settings, locale: resolveLocale(settings.language) })
  },
  patchSettings: async (patch) => {
    const prev = get().settings
    if (prev) get().setSettings({ ...prev, ...patch })
    try {
      const next = await api.updateSettings(patch)
      get().setSettings(next)
      return next
    } catch (e) {
      if (prev) get().setSettings(prev)
      throw e
    }
  },
}))

let booted: Promise<void> | null = null

export function bootstrap(): Promise<void> {
  if (booted) return booted
  applyTheme(storedTheme())
  onPrefsChanged((theme, language) => {
    applyTheme(theme)
    const s = useApp.getState().settings
    if (s && (s.theme !== theme || s.language !== language)) {
      useApp.setState({ settings: { ...s, theme, language }, locale: resolveLocale(language) })
    } else {
      useApp.setState({ locale: resolveLocale(language) })
    }
  })
  const route = window.location.hash.replace(/^#\/?/, '')
  const needsState = route === '' || route.startsWith('host-overlay')
  booted = (async () => {
    if (needsState) await listen('app-state', (s) => useApp.getState().setState(s))
    try {
      const [state, settings] = await Promise.all([needsState ? api.appState() : null, api.getSettings()])
      if (state) useApp.getState().setState(state)
      useApp.getState().setSettings(settings)
    } catch (e) {
      useApp.setState({ loadError: e instanceof Error ? e.message : String(e) })
    }
  })()
  return booted
}

export function useT() {
  const locale = useApp((s) => s.locale)
  return (key: MessageKey, vars?: Record<string, string | number>) => translate(locale, key, vars)
}

export type TFn = ReturnType<typeof useT>
