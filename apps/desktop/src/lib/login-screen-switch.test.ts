// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { AppState, Settings } from './types'

const api = vi.hoisted(() => ({
  loginScreenEnable: vi.fn(),
  loginScreenDisable: vi.fn(),
  appState: vi.fn(),
  getSettings: vi.fn(),
}))
vi.hoisted(() => {
  window.matchMedia = () => ({ matches: false, addEventListener: () => {} }) as unknown as MediaQueryList
})
vi.mock('./api', async (original) => ({ ...(await original<typeof import('./api')>()), api }))

const { switchLoginScreen, useLoginScreenSwitch } = await import('./login-screen-switch')
const { useApp } = await import('./store')

describe('switching "Available before login"', () => {
  beforeEach(() => {
    vi.resetAllMocks()
    localStorage.clear()
    useLoginScreenSwitch.setState({ pending: null, suggestionDone: false })
    useApp.setState({ state: null, settings: null })
    api.appState.mockResolvedValue({ loginScreen: { state: 'on', notes: [] } } as unknown as AppState)
    api.getSettings.mockResolvedValue({ launchAtLogin: true, theme: 'system', language: 'en' } as Settings)
  })

  it('has the new state and settings before it stops waiting', async () => {
    let answer = () => {}
    api.loginScreenEnable.mockReturnValue(new Promise<void>((r) => (answer = r)))
    const done = switchLoginScreen(true)
    expect(useLoginScreenSwitch.getState().pending).toBe(true)
    expect(await switchLoginScreen(false)).toBe(false)
    expect(api.loginScreenDisable).not.toHaveBeenCalled()
    answer()
    expect(await done).toBe(true)
    expect(useLoginScreenSwitch.getState()).toEqual({ pending: null, suggestionDone: true })
    expect(useApp.getState().state?.loginScreen.state).toBe('on')
    expect(useApp.getState().settings?.launchAtLogin).toBe(true)
  })

  it('says nothing when the prompt was closed', async () => {
    api.loginScreenEnable.mockRejectedValue({ code: 'cancelled', message: 'Cancelled' })
    expect(await switchLoginScreen(true)).toBe(false)
    expect(useLoginScreenSwitch.getState()).toEqual({ pending: null, suggestionDone: false })
    expect(api.appState).not.toHaveBeenCalled()
  })

  it('passes other errors on', async () => {
    api.loginScreenDisable.mockRejectedValue({ code: 'internal', message: 'No service' })
    await expect(switchLoginScreen(false)).rejects.toMatchObject({ message: 'No service' })
    expect(useLoginScreenSwitch.getState().pending).toBeNull()
  })
})
