import type { MessageKey } from './i18n'
import type { AppState, HostEvent, Settings } from './types'

type T = (key: MessageKey, vars?: Record<string, string | number>) => string

/** The viewer sees the login screen there: only view and control, everything else comes with the login. */
export function atLoginScreen(host: HostEvent | undefined): boolean {
  return host?.features.includes('login-screen') ?? false
}

/** What to know before restarting the remote computer. The login screen host comes back by itself. */
export function restartNotes(host: HostEvent): ('restart.noAutostart' | 'restart.approval' | 'restart.mac')[] {
  if (atLoginScreen(host)) return []
  const notes: ReturnType<typeof restartNotes> = []
  if (!host.features.includes('autostart')) notes.push('restart.noAutostart')
  if (host.authMode !== 'permanent-password') notes.push('restart.approval')
  if (host.os === 'macos') notes.push('restart.mac')
  return notes
}

const KNOWN_REASONS: Record<string, MessageKey> = {
  'Move RemoteControl to the Applications folder first': 'beforeLogin.moveApp',
  'Only the installed app can do this': 'beforeLogin.installedOnly',
}

export type LoginScreenNote = { tone: 'info' | 'warning'; text: string }

/** What the setting has to say besides its hint; empty when everything is fine. */
export function loginScreenNotes(state: AppState, t: T): LoginScreenNote[] {
  const { state: mode, reason, notes, error } = state.loginScreen
  if (mode === 'unsupported') {
    const known = reason && KNOWN_REASONS[reason]
    return [{ tone: 'info', text: known ? t(known) : reason || t('beforeLogin.unsupported') }]
  }
  if (mode === 'foreign') return [{ tone: 'info', text: t('beforeLogin.foreign') }]
  const on = mode === 'on'
  const out: LoginScreenNote[] = []
  if (on && error) out.push({ tone: 'warning', text: t('beforeLogin.error', { message: error }) })
  if (on && !state.permanentPasswordSet) out.push({ tone: 'warning', text: t('beforeLogin.noPassword') })
  if (notes.includes('wayland-login')) out.push({ tone: 'warning', text: t('beforeLogin.wayland') })
  if (on && notes.includes('disk-encryption'))
    out.push({ tone: 'info', text: t(state.os === 'macos' ? 'beforeLogin.diskMac' : 'beforeLogin.disk') })
  return out
}

/** Whether "Available before login" would help here: unattended access is set up and nothing stands in the way. */
export function suggestLoginScreen(state: AppState, settings: Settings): boolean {
  return (
    state.loginScreen.state === 'off' &&
    !state.loginScreen.notes.includes('wayland-login') &&
    state.permanentPasswordSet &&
    settings.acceptIncoming !== 'off' &&
    state.hostSessions.length === 0
  )
}
