import { describe, expect, it } from 'vitest'
import { translate } from './i18n'
import { atLoginScreen, loginScreenNotes, restartNotes, suggestLoginScreen } from './login-screen'
import type { AppState, HostEvent, LoginScreen, Settings } from './types'

const t = (key: Parameters<typeof translate>[1], vars?: Record<string, string | number>) => translate('de', key, vars)

const host = (extra: Partial<HostEvent>) =>
  ({ os: 'windows', authMode: 'permanent-password', features: ['restart', 'autostart', 'lock'], ...extra }) as HostEvent

const app = (loginScreen: Partial<LoginScreen>, extra: Partial<AppState> = {}) =>
  ({
    os: 'macos',
    permanentPasswordSet: true,
    hostSessions: [],
    loginScreen: { state: 'off', notes: [], ...loginScreen },
    ...extra,
  }) as unknown as AppState

const texts = (s: AppState) => loginScreenNotes(s, t).map((n) => n.text)

describe('login screen', () => {
  it('is told by the host', () => {
    expect(atLoginScreen(undefined)).toBe(false)
    expect(atLoginScreen(host({}))).toBe(false)
    expect(atLoginScreen(host({ features: ['restart', 'login-screen'] }))).toBe(true)
  })

  it('needs no warning before a restart', () => {
    expect(restartNotes(host({}))).toEqual([])
    expect(restartNotes(host({ os: 'macos', features: ['restart'], authMode: 'approved' }))).toEqual([
      'restart.noAutostart',
      'restart.approval',
      'restart.mac',
    ])
    expect(restartNotes(host({ os: 'macos', features: ['restart', 'autostart', 'login-screen'] }))).toEqual([])
    expect(restartNotes(host({ features: ['restart', 'login-screen'] }))).toEqual(['restart.diskLocked'])
  })

  it('has nothing to say when all is well', () => {
    expect(texts(app({}))).toEqual([])
    expect(texts(app({ state: 'on' }))).toEqual([])
  })

  it('explains what applies', () => {
    expect(texts(app({ state: 'on', notes: ['disk-encryption'] }))[0]).toContain('FileVault')
    expect(texts(app({ state: 'on', notes: ['disk-encryption'] }, { os: 'linux' }))[0]).toContain('Festplatte')
    expect(texts(app({ state: 'off', notes: ['disk-encryption'], error: 'x' }))).toEqual([])
    expect(texts(app({ state: 'off', notes: ['wayland-login'] }))[0]).toContain('Wayland')
    expect(texts(app({ state: 'on', error: 'no picture' }))).toEqual(['Zuletzt am Anmeldebildschirm: no picture'])
    expect(texts(app({ state: 'on', error: 'The service is not running' }))).toEqual([t('beforeLogin.notRunning')])
    expect(texts(app({ state: 'on', error: 'No permanent password is set' }))).toEqual([])
    expect(texts(app({ state: 'on', error: 'x', notes: ['wayland-login'] }))).toEqual([t('beforeLogin.wayland')])
    expect(texts(app({ state: 'on' }, { permanentPasswordSet: false }))[0]).toContain('dauerhaftes Passwort')
    expect(loginScreenNotes(app({ state: 'foreign' }), t)).toHaveLength(1)
  })

  it('translates known reasons and passes others on', () => {
    const reason = (r?: string) => texts(app({ state: 'unsupported', reason: r }))
    expect(reason('Move RemoteControl to the Applications folder first')).toEqual([t('beforeLogin.moveApp')])
    expect(reason('Only the installed app can do this')).toEqual([t('beforeLogin.installedOnly')])
    expect(reason('Needs systemd')).toEqual(['Needs systemd'])
    expect(reason()).toEqual([t('beforeLogin.unsupported')])
  })

  it('is suggested only where it helps', () => {
    const settings = { acceptIncoming: 'ask' } as Settings
    expect(suggestLoginScreen(app({}), settings)).toBe(true)
    expect(suggestLoginScreen(app({ notes: ['disk-encryption'] }), settings)).toBe(true)
    for (const state of ['on', 'unsupported', 'foreign'] as const)
      expect(suggestLoginScreen(app({ state }), settings)).toBe(false)
    expect(suggestLoginScreen(app({}, { permanentPasswordSet: false }), settings)).toBe(false)
    expect(suggestLoginScreen(app({ notes: ['wayland-login'] }), settings)).toBe(false)
    expect(suggestLoginScreen(app({}, { hostSessions: [{}] as AppState['hostSessions'] }), settings)).toBe(false)
    expect(suggestLoginScreen(app({}), { acceptIncoming: 'off' } as Settings)).toBe(false)
  })
})
