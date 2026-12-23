import { create } from 'zustand'
import { api, toApiError } from './api'
import { useApp } from './store'

const SUGGESTION_KEY = 'rc.loginScreenSuggestion'

type LoginScreenSwitch = {
  /** What is being switched to while the administrator prompt is open. */
  pending: boolean | null
  suggestionDone: boolean
}

export const useLoginScreenSwitch = create<LoginScreenSwitch>(() => ({
  pending: null,
  suggestionDone: localStorage.getItem(SUGGESTION_KEY) === 'done',
}))

export function finishLoginScreenSuggestion() {
  localStorage.setItem(SUGGESTION_KEY, 'done')
  useLoginScreenSwitch.setState({ suggestionDone: true })
}

/** Shows the administrator prompt. Returns false when the user closed it. */
export async function switchLoginScreen(on: boolean): Promise<boolean> {
  if (useLoginScreenSwitch.getState().pending !== null) return false
  useLoginScreenSwitch.setState({ pending: on })
  try {
    await (on ? api.loginScreenEnable() : api.loginScreenDisable())
    // Turning it on turns "Open at login" on, too.
    const [state, settings] = await Promise.all([api.appState(), api.getSettings()])
    useApp.getState().setState(state)
    useApp.getState().setSettings(settings)
    finishLoginScreenSuggestion()
    return true
  } catch (e) {
    if (toApiError(e).code === 'cancelled') return false
    throw e
  } finally {
    useLoginScreenSwitch.setState({ pending: null })
  }
}
